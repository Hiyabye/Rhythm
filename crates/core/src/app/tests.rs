//! `App` against a temporary data directory with a no-op shell and fake
//! Studium views. No window, network request or embedding server.
use super::*;
use crate::extensions::STUDIUM;
use std::{
    path::{Path, PathBuf},
    sync::atomic::AtomicUsize,
    time::Duration,
};

struct NoWindow;

impl Shell for NoWindow {
    fn run_on_main_thread(&self, task: Box<dyn FnOnce() + Send>) -> Result<(), String> {
        task();
        Ok(())
    }
    fn show_main_window(&self) -> Result<(), String> {
        Ok(())
    }
}

/// The feed loop starts with the notices extension; its first sync is put
/// off so that no test sends a request.
fn open(root: &Path) -> Result<App, OpenError> {
    let app = App::open_in_dir(root.join("data"), &root.join("resources"), config())?;
    app.feed.postpone();
    Ok(app)
}

pub(super) fn config() -> Config {
    Config {
        identifier: "io.github.hiyabye.rhythm.test".into(),
        user_agent: "Rhythm/test",
        updater: None,
        runtime: Handle::current(),
        shell: Arc::new(NoWindow),
    }
}

async fn seed_feed_notice(app: &App) -> i64 {
    use crate::{archive::sync::with_store, extensions::NOTICES};

    const SOURCE: &str = "sogang-academic";
    app.settings().set_extension(NOTICES, true).await.unwrap();
    let group = with_store(app.store_for_test(), |s| {
        Ok(s.source(SOURCE)?.definition.group.unwrap())
    })
    .unwrap();
    app.archive().set_group(&group, true).await.unwrap();
    app.archive().subscribe(SOURCE, true).await.unwrap();
    with_store(app.store_for_test(), |s| {
        s.feed_notice_for_test(SOURCE, "551637", "수강 안내", "수강 신청 요약", false)
    })
    .unwrap()
}

#[tokio::test]
async fn open_in_dir_rejects_school_requests_locally() {
    let directory = tempfile::tempdir().unwrap();
    let app = open(directory.path()).unwrap();
    let id = seed_feed_notice(&app).await;
    let archive = app.archive();
    assert_eq!(
        archive.fetch_body(id).await.unwrap_err(),
        "테스트에서는 네트워크를 쓰지 않습니다."
    );
    assert!(archive.document(id, None).await.unwrap().summary_only);
}

#[tokio::test]
async fn open_in_dir_with_network_stores_the_scripted_school_body() {
    use crate::archive::network::{Access, Fetch};

    const ROBOTS: &str = "https://www.sogang.ac.kr/robots.txt";
    const DETAIL: &str = "https://www.sogang.ac.kr/api/api/v1/mainKo/BbsData?pkId=551637";
    let requests = Arc::new(Mutex::new(Vec::new()));
    let network = TestNetwork::new({
        let requests = requests.clone();
        move |request| {
            let url = request.url.to_string();
            requests.lock().unwrap().push((url.clone(), request.access));
            Box::pin(async move {
                let (bytes, mime) = match url.as_str() {
                    ROBOTS => (b"User-agent: *\nAllow: /\n".to_vec(), "text/plain"),
                    DETAIL => {
                        let mut detail: serde_json::Value = serde_json::from_str(include_str!(
                            "../../../sources/src/fixtures/main-detail.json"
                        ))
                        .unwrap();
                        detail["data"]["content"] =
                            serde_json::json!("<p>수강 신청 본문입니다.</p>");
                        (serde_json::to_vec(&detail).unwrap(), "application/json")
                    }
                    _ => return Err(format!("Unexpected test request: {url}").into()),
                };
                assert!(bytes.len() <= request.limit);
                Ok(Fetch::Body {
                    bytes,
                    mime: Some(mime.into()),
                    etag: None,
                    last_modified: None,
                })
            })
        }
    });
    let directory = tempfile::tempdir().unwrap();
    let app = App::open_in_dir_with_network(
        directory.path().join("data"),
        &directory.path().join("resources"),
        config(),
        network,
    )
    .unwrap();
    let id = seed_feed_notice(&app).await;
    let archive = app.archive();
    archive.fetch_body(id).await.unwrap();
    assert_eq!(
        *requests.lock().unwrap(),
        [
            (ROBOTS.into(), Access::Source),
            (DETAIL.into(), Access::Source)
        ]
    );
    let stored = archive.document(id, None).await.unwrap();
    assert!(!stored.summary_only);
    assert_eq!(stored.body_text, "수강 신청 본문입니다.");
}

/// Counts what core asks of the shell's Studium views. `open` says whether a
/// window is open for `capture_close` to capture.
#[derive(Default)]
pub(super) struct Views {
    open: AtomicBool,
    starts: AtomicUsize,
    refreshes: AtomicUsize,
    quiesces: AtomicUsize,
    pub(super) shutdowns: AtomicUsize,
    closes: AtomicUsize,
}

const TICKET: u64 = 7;

impl StudiumViews for Views {
    fn start(self: Arc<Self>) -> Result<(), String> {
        self.starts.fetch_add(1, Ordering::AcqRel);
        Ok(())
    }
    fn refresh(&self) {
        self.refreshes.fetch_add(1, Ordering::AcqRel);
    }
    fn quiesce(&self) -> BoxFuture<'_, ()> {
        self.quiesces.fetch_add(1, Ordering::AcqRel);
        Box::pin(async {})
    }
    fn resume_after_quiesce(self: Arc<Self>) -> BoxFuture<'static, ()> {
        Box::pin(async move {
            let _ = self.start();
        })
    }
    fn shutdown(&self) -> BoxFuture<'_, ()> {
        self.shutdowns.fetch_add(1, Ordering::AcqRel);
        Box::pin(async {})
    }
    fn capture_close(&self) -> Option<CloseTicket> {
        self.open
            .load(Ordering::Acquire)
            .then(|| CloseTicket(Box::new(TICKET)))
    }
    fn close(self: Arc<Self>, ticket: CloseTicket) -> BoxFuture<'static, Result<(), String>> {
        Box::pin(async move {
            assert_eq!(*ticket.0.downcast::<u64>().unwrap(), TICKET);
            self.open.store(false, Ordering::Release);
            self.closes.fetch_add(1, Ordering::AcqRel);
            Ok(())
        })
    }
}

fn count(counter: &AtomicUsize) -> usize {
    counter.load(Ordering::Acquire)
}

async fn next(events: &mut broadcast::Receiver<Event>) -> Event {
    tokio::time::timeout(Duration::from_secs(2), events.recv())
        .await
        .expect("no event arrived")
        .unwrap()
}

#[tokio::test]
async fn saved_settings_reach_subscribers_and_survive_reopen() {
    let directory = tempfile::tempdir().unwrap();
    let app = open(directory.path()).unwrap();
    let mut events = app.events();
    let mut settings = app.settings().snapshot().await.unwrap().settings;
    settings.theme = "dark".into();
    settings.clock_format = "24h".into();
    let saved = app.settings().save(settings).await.unwrap();
    assert_eq!(saved.settings.theme, "dark");
    assert!(matches!(next(&mut events).await, Event::ThemeChanged(theme) if theme == "dark"));
    assert!(matches!(
        next(&mut events).await,
        Event::ClockFormatChanged(format) if format == "24h"
    ));
    app.shutdown().await;
    drop(app);

    let app = open(directory.path()).unwrap();
    let reopened = app.settings().snapshot().await.unwrap();
    assert_eq!(reopened.settings.theme, "dark");
    assert_eq!(reopened.settings.clock_format, "24h");
    app.shutdown().await;
}

#[tokio::test]
async fn the_shell_reads_lifecycle_and_update_check_through_settings() {
    use crate::extensions::PROACTIVE;
    let directory = tempfile::tempdir().unwrap();
    let app = open(directory.path()).unwrap();
    assert_eq!(app.data_root(), directory.path().join("data"));
    let both = Lifecycle {
        close_to_background: true,
        start_hidden: true,
    };

    // A new profile checks for updates automatically (#38).
    let settings = app.settings();
    assert!(settings.update_check().unwrap());
    assert!(settings.update_check_due());
    settings.record_update_check();
    assert!(!settings.update_check_due());
    assert!(!settings.set_update_check(false).unwrap());

    settings.set_close_to_background(true).await.unwrap();
    settings.set_start_hidden(true).await.unwrap();
    // Both switches apply only while `proactive` is on.
    assert_eq!(settings.lifecycle(), Lifecycle::default());
    settings.set_extension(PROACTIVE, true).await.unwrap();
    assert_eq!(app.settings().lifecycle(), both);

    assert!(!app.exiting());
    app.shutdown().await;
    assert!(app.exiting());
    drop(app);

    let app = open(directory.path()).unwrap();
    assert_eq!(app.settings().lifecycle(), both);
    assert!(!app.settings().update_check().unwrap());
    assert!(!app.settings().update_check_due());
    app.shutdown().await;
}

#[tokio::test]
async fn a_second_open_of_the_same_data_directory_is_locked() {
    let directory = tempfile::tempdir().unwrap();
    let app = open(directory.path()).unwrap();
    assert!(matches!(open(directory.path()), Err(OpenError::Locked(_))));
    app.shutdown().await;
    drop(app);
    open(directory.path()).unwrap().shutdown().await;
}

#[tokio::test]
async fn turning_studium_off_closes_the_window_captured_under_the_store_lock() {
    let directory = tempfile::tempdir().unwrap();
    let app = open(directory.path()).unwrap();
    let views = Arc::new(Views::default());
    let _ = app.views.set(views.clone());

    let on = app.settings().set_extension(STUDIUM, true).await.unwrap();
    assert!(on.extensions.iter().any(|e| e.id == STUDIUM && e.enabled));
    views.open.store(true, Ordering::Release);
    let off = app.settings().set_extension(STUDIUM, false).await.unwrap();
    assert!(off.extensions.iter().any(|e| e.id == STUDIUM && !e.enabled));
    assert_eq!(count(&views.closes), 1);
    assert!(!views.open.load(Ordering::Acquire));
    // Both changes redraw the views.
    assert_eq!(count(&views.refreshes), 2);

    // With no window open there is nothing to close.
    app.settings().set_extension(STUDIUM, true).await.unwrap();
    app.settings().set_extension(STUDIUM, false).await.unwrap();
    assert_eq!(count(&views.closes), 1);
    app.shutdown().await;
}

#[tokio::test]
async fn maintenance_pauses_the_views_and_its_guard_restarts_them() {
    let directory = tempfile::tempdir().unwrap();
    let app = open(directory.path()).unwrap();
    let views = Arc::new(Views::default());
    let _ = app.views.set(views.clone());

    let guard = app.exclusive_maintenance().await.unwrap();
    assert_eq!(count(&views.quiesces), 1);
    assert_eq!(count(&views.starts), 0);
    // Admission is closed while maintenance holds the data directory.
    assert!(app.settings().snapshot().await.is_err());
    // An update install stops the engine while the guard keeps classification
    // paused; with no engine loaded that returns at once.
    tokio::time::timeout(Duration::from_secs(5), guard.stop_ai_engine())
        .await
        .expect("the paused classifier does not hold the engine")
        .unwrap();
    drop(guard);
    assert_eq!(count(&views.starts), 1);
    assert!(app.settings().snapshot().await.is_ok());

    app.shutdown().await;
    assert_eq!(count(&views.shutdowns), 1);
}

#[tokio::test]
async fn a_maintenance_call_dropped_while_the_classifier_quiesces_resumes_the_work() {
    let directory = tempfile::tempdir().unwrap();
    let app = Arc::new(open(directory.path()).unwrap());
    let views = Arc::new(Views::default());
    let _ = app.views.set(views.clone());

    // A batch in flight keeps the classifier's quiesce waiting.
    let in_flight = app.classifier.quiesce().await;
    let task = tokio::spawn({
        let app = app.clone();
        async move { app.exclusive_maintenance().await.map(|_| ()) }
    });
    let waited = tokio::time::timeout(Duration::from_secs(5), async {
        while app.settings().snapshot().await.is_ok() || count(&views.quiesces) == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    assert!(waited.is_ok(), "maintenance never closed the gate");
    // Past the exclusive acquisition, now waiting on the classifier.
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!task.is_finished());
    assert_eq!(count(&views.starts), 0);

    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    assert_eq!(count(&views.starts), 1);
    assert!(app.settings().snapshot().await.is_ok());
    drop(in_flight);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(count(&views.starts), 1, "resumed exactly once");
    app.shutdown().await;
}

#[tokio::test]
async fn a_source_subscribes_only_while_its_extension_is_on() {
    use crate::{archive::catalog::CYBERCAMPUS_SOURCE_ID, extensions::CYBERCAMPUS};
    let directory = tempfile::tempdir().unwrap();
    let app = open(directory.path()).unwrap();
    let subscribed = |sources: &[crate::archive::model::SourceInfo]| {
        sources
            .iter()
            .find(|source| source.definition.id == CYBERCAMPUS_SOURCE_ID)
            .unwrap()
            .subscribed
    };
    let before = subscribed(&app.archive().sources().await.unwrap());

    let refused = app
        .archive()
        .subscribe(CYBERCAMPUS_SOURCE_ID, !before)
        .await;
    assert!(refused.unwrap_err().contains("확장 기능"));
    assert_eq!(subscribed(&app.archive().sources().await.unwrap()), before);

    app.settings()
        .set_extension(CYBERCAMPUS, true)
        .await
        .unwrap();
    let changed = app
        .archive()
        .subscribe(CYBERCAMPUS_SOURCE_ID, !before)
        .await
        .unwrap();
    assert_eq!(subscribed(&changed.sources), !before);
    app.shutdown().await;
}

/// The `.ics` names the app's version from the shell's user agent, not
/// core's own package version.
#[tokio::test]
async fn the_calendar_export_names_the_app_version() {
    use crate::{extensions::CALENDAR, storage::calendar::TodoInput};
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let app = App::open_in_dir(
        root.join("data"),
        &root.join("resources"),
        Config {
            user_agent: "Rhythm/3.0.0",
            ..config()
        },
    )
    .unwrap();
    app.feed.postpone();
    app.settings().set_extension(CALENDAR, true).await.unwrap();
    let todo = TodoInput {
        title: "보고서 제출".into(),
        day: "2026-12-03".into(),
        ..TodoInput::default()
    };
    app.calendar().create_todo(&todo).await.unwrap();
    let file = root.join("calendar.ics");
    app.calendar().export(&file).await.unwrap();
    let text = std::fs::read_to_string(&file).unwrap();
    assert_eq!(
        text.split("\r\n").nth(2),
        Some("PRODID:-//Rhythm//Rhythm 3.0.0//KO")
    );
    app.shutdown().await;
}

#[tokio::test]
async fn the_calendar_opens_only_while_its_extension_is_on() {
    use crate::{
        extensions::{CALENDAR, WEEK},
        storage::calendar::TodoInput,
    };
    let directory = tempfile::tempdir().unwrap();
    let app = open(directory.path()).unwrap();
    let (from, to) = ("2026-12-01", "2026-12-07");
    let todo = TodoInput {
        title: "보고서 제출".into(),
        day: "2026-12-03".into(),
        ..TodoInput::default()
    };
    let file = directory.path().join("calendar.ics");
    let off = |error: String| assert!(error.contains("확장 기능"), "{error}");

    // Everything off: the page's reads, switches, writes and export are closed.
    off(app.calendar().todos(from, to).await.unwrap_err());
    off(app.calendar().overdue_todos(from).await.unwrap_err());
    off(app.calendar().notice_dates(from, to).await.unwrap_err());
    off(app.calendar().set_all_deadlines(true).await.unwrap_err());
    off(app.calendar().set_academic(false).await.unwrap_err());
    off(app.calendar().create_todo(&todo).await.unwrap_err());
    off(app.calendar().export(&file).await.unwrap_err());
    assert!(!file.exists());
    // The reader is core: a notice's own dates need no extension.
    assert!(app.archive().document_dates(1).await.unwrap().is_empty());

    // The week pane shares the notice dates, nothing else.
    app.settings().set_extension(WEEK, true).await.unwrap();
    let dates = app.calendar().notice_dates(from, to).await.unwrap();
    assert!(!dates.all_deadlines && dates.academic);
    off(app.calendar().todos(from, to).await.unwrap_err());
    off(app.calendar().overdue_todos(from).await.unwrap_err());
    off(app.calendar().set_all_deadlines(true).await.unwrap_err());

    app.settings().set_extension(CALENDAR, true).await.unwrap();
    let created = app.calendar().create_todo(&todo).await.unwrap();
    assert_eq!(app.calendar().todos(from, to).await.unwrap(), [created]);
    app.calendar().set_all_deadlines(true).await.unwrap();
    app.calendar().set_academic(false).await.unwrap();
    let dates = app.calendar().notice_dates(from, to).await.unwrap();
    assert!(dates.all_deadlines && !dates.academic);
    let exported = app.calendar().export(&file).await.unwrap();
    assert_eq!((exported.todos, exported.deadlines), (1, 0));
    assert!(std::fs::read_to_string(&file)
        .unwrap()
        .contains("SUMMARY:보고서 제출"));
    let past = app
        .calendar()
        .create_todo(&TodoInput {
            title: "지난 일".into(),
            day: "2026-11-30".into(),
            ..TodoInput::default()
        })
        .await
        .unwrap();
    assert_eq!(app.calendar().overdue_todos(from).await.unwrap(), [past]);

    // Off again: the todo and both switches are kept, and the week pane still
    // reads the dates.
    app.settings().set_extension(CALENDAR, false).await.unwrap();
    off(app.calendar().todos(from, to).await.unwrap_err());
    let dates = app.calendar().notice_dates(from, to).await.unwrap();
    assert!(dates.all_deadlines && !dates.academic);
    app.settings().set_extension(WEEK, false).await.unwrap();
    off(app.calendar().notice_dates(from, to).await.unwrap_err());
    app.settings().set_extension(CALENDAR, true).await.unwrap();
    assert_eq!(app.calendar().todos(from, to).await.unwrap().len(), 1);
    app.shutdown().await;
}

#[tokio::test]
async fn a_clicked_reminder_is_handed_over_once_and_only_while_the_calendar_is_on() {
    use crate::extensions::CALENDAR;
    let directory = tempfile::tempdir().unwrap();
    let app = open(directory.path()).unwrap();

    // A click that arrives with the calendar off is dropped, not kept for later.
    app.proactive.set_reminder_activation("2026-12-03");
    assert_eq!(app.calendar().reminder_activation().await.unwrap(), None);
    app.settings().set_extension(CALENDAR, true).await.unwrap();
    assert_eq!(app.calendar().reminder_activation().await.unwrap(), None);

    app.proactive.set_reminder_activation("2026-12-03");
    assert_eq!(
        app.calendar().reminder_activation().await.unwrap(),
        Some("2026-12-03".into())
    );
    assert_eq!(app.calendar().reminder_activation().await.unwrap(), None);
    app.shutdown().await;
}

/// A todo reminder sent by an earlier Rhythm process, with the token its
/// click carries and the todo's day: what a click while Rhythm was closed
/// finds after the next launch.
#[cfg(any(windows, target_os = "macos"))]
async fn reminder_sent_before_quitting(directory: &std::path::Path) -> (String, String) {
    use crate::archive::sync::with_store;
    use crate::extensions::{CALENDAR, PROACTIVE};
    use crate::storage::calendar::TodoInput;
    let token = "ab".repeat(32);
    let tomorrow = jiff::ZonedDateTime::now().date().tomorrow().unwrap();
    let day = tomorrow.to_string();
    let app = open(directory).unwrap();
    app.settings().set_extension(CALENDAR, true).await.unwrap();
    app.settings().set_extension(PROACTIVE, true).await.unwrap();
    with_store(app.store_for_test(), |s| {
        let mut settings = s.proactive_settings()?;
        settings.notifications_enabled = true;
        settings.quiet_hours.enabled = false;
        s.proactive_save_settings(&settings)?;
        let todo = s.calendar_create_todo(&TodoInput {
            title: "보고서".into(),
            day: day.clone(),
            time: Some("09:00".into()),
            reminder_minutes: Some(1440),
            ..TodoInput::default()
        })?;
        let sent = tomorrow.yesterday().unwrap().at(9, 5, 0, 0);
        s.calendar_reminder_reserve(todo.id, &token, sent)?
            .ok_or_else(|| "not reserved".to_string())?;
        Ok(())
    })
    .unwrap();
    app.shutdown().await;
    (token, day)
}

/// A reminder toast clicked while Rhythm is closed launches a new process
/// with its URI (#623): the token outlives the process that sent the toast,
/// and the click opens the todo's day once, for the window to read.
#[cfg(windows)]
#[tokio::test]
async fn a_reminder_clicked_while_closed_opens_its_day_after_launch() {
    let directory = tempfile::tempdir().unwrap();
    let (token, day) = reminder_sent_before_quitting(directory.path()).await;
    let app = open(directory.path()).unwrap();
    let uri = format!("{}{token}", crate::proactive::reminder_prefix());
    assert!(app.notification_activation(&uri).await.unwrap());
    assert_eq!(
        app.calendar().reminder_activation().await.unwrap(),
        Some(day)
    );
    assert!(!app.notification_activation(&uri).await.unwrap(), "one use");
    app.shutdown().await;
}

/// The macOS form of the same click (#625): the alert's request id carries
/// the token, and it reaches the next process through the notification
/// delegate with no response task waiting. Other alerts' ids do nothing.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn a_macos_reminder_clicked_while_closed_opens_its_day_after_launch() {
    let directory = tempfile::tempdir().unwrap();
    let (token, day) = reminder_sent_before_quitting(directory.path()).await;
    let app = open(directory.path()).unwrap();
    // A seat alert or notice digest from the earlier process: a UUID id.
    assert!(!app
        .notification_click("5F0A6C3E-2B7D-4E8A-9C1F-0D2E3B4A5C6D")
        .await
        .unwrap());
    let id = format!("reminder.{token}");
    assert!(app.notification_click(&id).await.unwrap());
    assert_eq!(
        app.calendar().reminder_activation().await.unwrap(),
        Some(day)
    );
    assert!(!app.notification_click(&id).await.unwrap(), "one use");
    app.shutdown().await;
}

/// A new-mail notification sent by an earlier Rhythm process (#723), with
/// the token its click carries.
#[cfg(any(windows, target_os = "macos"))]
async fn mail_notification_sent_before_quitting(directory: &std::path::Path) -> String {
    use crate::archive::sync::with_store;
    use crate::extensions::{EMAIL, PROACTIVE};
    use crate::mail::session::{Folder, Meta, Role};
    let token = "cd".repeat(32);
    let app = open(directory).unwrap();
    app.settings().set_extension(EMAIL, true).await.unwrap();
    app.settings().set_extension(PROACTIVE, true).await.unwrap();
    with_store(app.store_for_test(), |s| {
        let mut settings = s.proactive_settings()?;
        settings.notifications_enabled = true;
        settings.quiet_hours.enabled = false;
        s.proactive_save_settings(&settings)?;
        s.mail_set_notify(true)?;
        let account = s.mail_add_account(
            "naver",
            "me@naver.com",
            &[Folder {
                name: "INBOX".into(),
                delimiter: None,
                role: Some(Role::Inbox),
                selectable: true,
            }],
        )?;
        let message = crate::storage::mail::NewMessage {
            meta: Meta {
                uid: 2,
                flags: Vec::new(),
                internal_date: None,
                size: 1,
            },
            parsed: Default::default(),
            too_large: false,
        };
        s.mail_insert_new_messages(account.folders[0].id, &[message], Some(1))?;
        s.mail_notification_reserve(&token)?
            .ok_or_else(|| "not reserved".to_string())?;
        Ok(())
    })
    .unwrap();
    app.shutdown().await;
    token
}

/// A new-mail toast clicked while Rhythm is closed launches it with its URI:
/// the click opens the 메일 page once.
#[cfg(windows)]
#[tokio::test]
async fn a_mail_notification_clicked_while_closed_opens_mail_after_launch() {
    let directory = tempfile::tempdir().unwrap();
    let token = mail_notification_sent_before_quitting(directory.path()).await;
    let app = open(directory.path()).unwrap();
    let uri = format!("{}{token}", crate::proactive::mail_prefix());
    assert!(app.notification_activation(&uri).await.unwrap());
    assert!(app.mail().notification_activation().await.unwrap());
    assert!(!app.notification_activation(&uri).await.unwrap(), "one use");
    app.shutdown().await;
}

/// The macOS form: the request id `mail.<token>` reaches the next process
/// through the notification delegate, beside a reminder's `reminder.` id.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn a_macos_mail_notification_clicked_while_closed_opens_mail_after_launch() {
    let directory = tempfile::tempdir().unwrap();
    let token = mail_notification_sent_before_quitting(directory.path()).await;
    let app = open(directory.path()).unwrap();
    // A reminder id with this token is not a reminder that was sent.
    assert!(!app
        .notification_click(&format!("reminder.{token}"))
        .await
        .unwrap());
    let id = format!("mail.{token}");
    assert!(app.notification_click(&id).await.unwrap());
    assert!(app.mail().notification_activation().await.unwrap());
    assert!(!app.notification_click(&id).await.unwrap(), "one use");
    app.shutdown().await;
}

#[tokio::test]
async fn the_menu_opens_only_while_its_extension_is_on() {
    use crate::extensions::MEALS;
    let directory = tempfile::tempdir().unwrap();
    let app = open(directory.path()).unwrap();
    let off = "식단 확장 기능이 꺼져 있습니다.";
    assert_eq!(app.meals().weeks().await.unwrap_err(), off);

    app.settings().set_extension(MEALS, true).await.unwrap();
    let meals = app.meals().weeks().await.unwrap();
    // No feed has synced, so there is no week; today is a calendar day.
    assert!(meals.weeks.is_empty());
    assert!(meals.today.parse::<jiff::civil::Date>().is_ok());

    app.settings().set_extension(MEALS, false).await.unwrap();
    assert_eq!(app.meals().weeks().await.unwrap_err(), off);
    app.shutdown().await;
}

#[tokio::test]
async fn countdowns_open_only_while_their_extension_is_on() {
    use crate::extensions::DDAY;
    use crate::storage::dday::CountdownInput;
    let directory = tempfile::tempdir().unwrap();
    let app = open(directory.path()).unwrap();
    let off = "디데이 확장 기능이 꺼져 있습니다.";
    let input = CountdownInput {
        title: "기말고사".into(),
        target_day: "2027-01-15".into(),
    };
    assert_eq!(app.dday().list().await.unwrap_err(), off);
    assert_eq!(app.dday().create(&input).await.unwrap_err(), off);

    app.settings().set_extension(DDAY, true).await.unwrap();
    let created = app.dday().create(&input).await.unwrap();
    assert_eq!(created.title, "기말고사");
    assert_eq!(
        app.dday().list().await.unwrap(),
        std::slice::from_ref(&created)
    );
    let changed = app
        .dday()
        .update(
            created.id,
            &CountdownInput {
                title: "기말고사".into(),
                target_day: "2027-01-20".into(),
            },
        )
        .await
        .unwrap();
    assert_eq!(changed.target_day, "2027-01-20");
    app.dday().delete(created.id).await.unwrap();
    assert!(app.dday().list().await.unwrap().is_empty());

    app.settings().set_extension(DDAY, false).await.unwrap();
    assert_eq!(app.dday().list().await.unwrap_err(), off);
    app.shutdown().await;
}

// `studium::jobs::tests` covers admission to `start` and `automatic_start`
// with a fake transport. This test checks the handle's settings.
#[tokio::test]
async fn studium_opens_only_while_its_extension_is_on_and_keeps_its_settings() {
    use crate::studium::model::AlertRuleInput;
    let directory = tempfile::tempdir().unwrap();
    let app = open(directory.path()).unwrap();
    let views = Arc::new(Views::default());
    let _ = app.views.set(views.clone());
    // In catalog order, as the store returns them.
    let rooms = ["19".to_string(), "5".to_string()];
    let rule = AlertRuleInput {
        enabled: true,
        kind: "remaining".into(),
        minimum: 3,
    };
    let off = |error: String| assert_eq!(error, "열람실 확장 기능이 꺼져 있습니다.");

    // Everything off: the page's read, every settings write and both checks
    // are closed (the app sends no seat request in any case).
    off(app.studium().snapshot().await.unwrap_err());
    off(app.studium().start().await.unwrap_err());
    off(app.studium().automatic_start().await.unwrap_err());
    off(app.studium_mini().start().await.unwrap_err());
    off(app.studium_mini().snapshot().await.unwrap_err());
    off(app
        .studium()
        .save_preferences(&rooms, "19")
        .await
        .unwrap_err());
    off(app.studium().set_view_room("5").await.unwrap_err());
    off(app.studium().save_interval(5).await.unwrap_err());
    off(app
        .studium()
        .save_favorites("5", &[3, 1])
        .await
        .unwrap_err());
    off(app.studium().save_alert("5", &rule).await.unwrap_err());
    assert_eq!(count(&views.refreshes), 0);
    assert_eq!(app.studium().notification_activation().await.unwrap(), None);

    app.settings().set_extension(STUDIUM, true).await.unwrap();
    let fresh = app.studium().snapshot().await.unwrap();
    assert!(!fresh.running && fresh.job_id.is_none() && !fresh.automatic.active);
    let before = count(&views.refreshes);

    let saved = app.studium().save_preferences(&rooms, "19").await.unwrap();
    assert_eq!(saved.preferences.room_ids, rooms);
    assert_eq!(saved.preferences.view_room, "19");
    let saved = app.studium().set_view_room("5").await.unwrap();
    assert_eq!(saved.preferences.view_room, "5");
    let saved = app.studium().save_interval(5).await.unwrap();
    assert_eq!(saved.automatic.interval_minutes, 5);
    let saved = app.studium().save_favorites("5", &[3, 1]).await.unwrap();
    assert_eq!(saved.favorites["5"], [1, 3]);
    let saved = app.studium().save_alert("5", &rule).await.unwrap();
    assert!(saved.alert_rules["5"].enabled && saved.alert_rules["5"].minimum == 3);
    // Each save asks the shell's views to redraw, and none starts a check.
    assert_eq!(count(&views.refreshes), before + 5);
    assert!(!saved.running && saved.job_id.is_none() && !saved.automatic.active);

    // The mini window's handle reads the same state and may switch the room.
    let foundation = app.studium_mini().app_snapshot().await.unwrap();
    assert!(foundation
        .extensions
        .iter()
        .any(|e| e.id == STUDIUM && e.enabled));
    let mini = app.studium_mini().set_view_room("19").await.unwrap();
    assert_eq!(mini.preferences.view_room, "19");
    assert_eq!(
        app.studium_mini()
            .snapshot()
            .await
            .unwrap()
            .preferences
            .view_room,
        "19"
    );

    // Off keeps every setting; a reopen keeps them too.
    app.settings().set_extension(STUDIUM, false).await.unwrap();
    off(app.studium().snapshot().await.unwrap_err());
    app.settings().set_extension(STUDIUM, true).await.unwrap();
    app.shutdown().await;
    drop(app);
    let app = open(directory.path()).unwrap();
    let kept = app.studium().snapshot().await.unwrap();
    assert_eq!(kept.preferences.room_ids, rooms);
    assert_eq!(kept.preferences.view_room, "19");
    assert_eq!(kept.automatic.interval_minutes, 5);
    assert_eq!(kept.favorites["5"], [1, 3]);
    assert!(kept.alert_rules["5"].enabled);
    assert!(!kept.running && !kept.automatic.active);
    app.shutdown().await;
}

/// The mini window's 자동 확인 switch runs the page's session: on is an
/// explicit start (refused while Studium is off), off pauses it, and turning
/// Studium off and on again never resumes it.
#[tokio::test]
async fn the_mini_automatic_switch_runs_the_pages_session_while_studium_is_on() {
    use crate::archive::network::Access;
    let requests = Arc::new(AtomicUsize::new(0));
    // Fails each request at once, which leaves the session waiting for its
    // next interval (only refusals and rate limits stop it).
    let network = TestNetwork::new({
        let requests = requests.clone();
        move |request| {
            assert_eq!(request.access, Access::Studium);
            requests.fetch_add(1, Ordering::AcqRel);
            Box::pin(async {
                Err("테스트에서는 네트워크를 쓰지 않습니다.".into())
            })
        }
    });
    let directory = tempfile::tempdir().unwrap();
    let app = App::open_in_dir_with_network(
        directory.path().join("data"),
        &directory.path().join("resources"),
        config(),
        network,
    )
    .unwrap();
    app.feed.postpone();
    let off = |error: String| assert_eq!(error, "열람실 확장 기능이 꺼져 있습니다.");
    async fn active(app: &App) -> bool {
        app.studium().snapshot().await.unwrap().automatic.active
    }

    // Off: switching on is refused and sends nothing; switching off is not.
    off(app.studium_mini().set_automatic(true).await.unwrap_err());
    app.studium_mini().set_automatic(false).await.unwrap();
    assert_eq!(requests.load(Ordering::Acquire), 0);

    app.settings().set_extension(STUDIUM, true).await.unwrap();
    assert!(!active(&app).await);
    let on = app.studium_mini().set_automatic(true).await.unwrap();
    assert!(on.automatic.active);
    assert!(active(&app).await, "the page reads the same session");
    // Switching on checks at once, as the page's 자동 확인 시작 does.
    tokio::time::timeout(Duration::from_secs(5), async {
        while requests.load(Ordering::Acquire) == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the session's first check sent a request");
    let paused = app.studium_mini().set_automatic(false).await.unwrap();
    assert!(!paused.automatic.active);
    assert!(!active(&app).await);

    // Turning Studium off ends a running session; on again does not resume it.
    assert!(
        app.studium_mini()
            .set_automatic(true)
            .await
            .unwrap()
            .automatic
            .active
    );
    app.settings().set_extension(STUDIUM, false).await.unwrap();
    off(app.studium_mini().snapshot().await.unwrap_err());
    off(app.studium_mini().set_automatic(true).await.unwrap_err());
    app.settings().set_extension(STUDIUM, true).await.unwrap();
    let sent = requests.load(Ordering::Acquire);
    assert!(
        !app.studium_mini()
            .snapshot()
            .await
            .unwrap()
            .automatic
            .active
    );
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(requests.load(Ordering::Acquire), sent);
    app.shutdown().await;
}

#[tokio::test]
async fn a_running_seat_check_refuses_new_targets_and_is_cancelled_by_its_id() {
    use crate::studium::{
        jobs::{start_with_transport, tests::BlockedTransport},
        model::RoomStatus,
    };
    let directory = tempfile::tempdir().unwrap();
    let app = open(directory.path()).unwrap();
    app.settings().set_extension(STUDIUM, true).await.unwrap();
    // A transport that never answers keeps the admitted check in flight.
    let transport = BlockedTransport::new();
    let started = start_with_transport(
        &app.studium,
        &app.operation_gate,
        &app.maintenance_shutdown,
        &app.store,
        transport.clone(),
    )
    .await
    .unwrap();
    transport.entered().await;
    let job = started.job_id.unwrap();

    let running = app.studium().snapshot().await.unwrap();
    assert!(running.running && running.job_id == Some(job));
    assert!(running
        .results
        .iter()
        .all(|room| room.status == RoomStatus::Loading));
    let refused = app.studium().save_preferences(&["19".into()], "19").await;
    assert!(refused.unwrap_err().contains("좌석 확인 중"));
    // Favorites may change during a check; the check keeps its generation.
    let saved = app.studium().save_favorites("5", &[7]).await.unwrap();
    assert!(saved.running && saved.job_id == Some(job));

    // Another id cancels nothing.
    assert!(app.studium().cancel(job + 1).await.unwrap().running);
    app.studium().cancel(job).await.unwrap();
    tokio::time::timeout(Duration::from_secs(5), app.studium.wait())
        .await
        .expect("the cancelled check never ended");
    let ended = app.studium().snapshot().await.unwrap();
    assert!(!ended.running);
    assert!(ended
        .results
        .iter()
        .all(|room| room.status == RoomStatus::Cancelled && room.result.is_none()));
    assert_eq!(transport.requests(), 1);
    app.shutdown().await;
}

fn classifier_loop_running(app: &App) -> bool {
    let loops = app.loops.lock().unwrap();
    loops
        .classifier
        .as_ref()
        .is_some_and(|l| !l.task.is_finished())
}

#[tokio::test]
async fn the_classifier_loop_runs_only_while_its_extension_is_on() {
    use crate::extensions::AI;
    let directory = tempfile::tempdir().unwrap();
    let app = open(directory.path()).unwrap();

    // Before `start` nothing runs, whatever the stored choice.
    app.settings().set_extension(AI, true).await.unwrap();
    assert!(!classifier_loop_running(&app));
    app.settings().set_extension(AI, false).await.unwrap();
    app.start(None);
    assert!(!classifier_loop_running(&app));

    app.settings().set_extension(AI, true).await.unwrap();
    assert!(classifier_loop_running(&app));
    // Another extension's change leaves the loop alone.
    app.settings().set_extension(STUDIUM, true).await.unwrap();
    assert!(classifier_loop_running(&app));

    // The disable returns only after the loop ended and released its engine.
    app.settings().set_extension(AI, false).await.unwrap();
    assert!(app.loops.lock().unwrap().classifier.is_none());
    assert_eq!(app.classifier.status().state, "disabled");
    app.settings().set_extension(AI, true).await.unwrap();
    assert!(classifier_loop_running(&app));
    app.shutdown().await;
    drop(app);

    // On at launch: `start` starts it.
    let app = open(directory.path()).unwrap();
    assert!(!classifier_loop_running(&app));
    app.start(None);
    assert!(classifier_loop_running(&app));
    app.shutdown().await;
}

// `install` is called only with an id the catalog does not have: a real id
// would start a model download from a test.
#[tokio::test]
async fn ai_opens_only_while_its_extension_is_on() {
    use crate::extensions::AI;
    let directory = tempfile::tempdir().unwrap();
    let app = open(directory.path()).unwrap();
    let picked = directory.path().join("picked");
    std::fs::create_dir(&picked).unwrap();
    let off = |error: String| assert_eq!(error, "AI 분류 확장 기능이 꺼져 있습니다.");

    // Everything off: the inventory, the switches and stored AI output are
    // closed. Only a cancel is never refused.
    off(app.ai().snapshot().await.err().unwrap());
    off(app.ai().model_directory().await.unwrap_err());
    off(app
        .ai()
        .set_model_directory(picked.clone())
        .await
        .unwrap_err());
    off(app.ai().reset_model_directory().await.unwrap_err());
    off(app.ai().install("no-such-model".into()).await.unwrap_err());
    off(app
        .ai()
        .remove("no-such-model".into(), true, false)
        .await
        .unwrap_err());
    off(app.ai().set_classification(false).await.unwrap_err());
    off(app.ai().classifications(&[1]).await.unwrap_err());
    off(app.ai().classification(1, 1).await.unwrap_err());
    off(app.ai().similar_notices(1).await.unwrap_err());
    off(app.ai().duplicate_notices(&[1]).await.err().unwrap());
    app.ai().cancel_download().await.unwrap();

    app.settings().set_extension(AI, true).await.unwrap();
    let fresh = app.ai().snapshot().await.ok().unwrap();
    assert!(!fresh.catalog.is_empty() && fresh.models.is_empty() && !fresh.busy);
    assert!(fresh.preferences.classification_enabled);
    assert!(fresh.preferences.model_directory.is_none());

    app.ai().set_classification(false).await.unwrap();
    assert_eq!(app.ai().model_directory().await.unwrap(), app.data_root);
    app.ai().set_model_directory(picked.clone()).await.unwrap();
    let changed = app.ai().snapshot().await.ok().unwrap();
    assert!(!changed.preferences.classification_enabled);
    let folder = changed.preferences.model_directory.unwrap();
    assert!(folder.ends_with("picked"), "{folder}");
    // The picker reopens on the chosen folder.
    assert_eq!(
        app.ai().model_directory().await.unwrap(),
        PathBuf::from(&folder)
    );
    // A folder that does not exist is refused and changes nothing.
    assert!(app
        .ai()
        .set_model_directory(directory.path().join("missing"))
        .await
        .is_err());
    app.ai().reset_model_directory().await.unwrap();
    let reset = app.ai().snapshot().await.ok().unwrap();
    assert!(reset.preferences.model_directory.is_none());

    // Input checks stay in core.
    let unknown = app.ai().install("no-such-model".into()).await.unwrap_err();
    assert!(unknown.contains("모델 목록"), "{unknown}");
    assert!(!app.models.busy());
    let unconfirmed = app.ai().remove("no-such-model".into(), false, false).await;
    assert!(unconfirmed.unwrap_err().contains("확인"));
    assert!(app.ai().classifications(&[0]).await.is_err());
    assert!(app.ai().classifications(&[1; 201]).await.is_err());
    assert!(app.ai().classification(1, 0).await.is_err());
    assert!(app.ai().similar_notices(0).await.is_err());
    assert!(app.ai().duplicate_notices(&[-1]).await.is_err());
    // Nothing is stored for these notices yet.
    assert!(app.ai().classifications(&[1, 2]).await.unwrap().is_empty());
    assert!(app.ai().classification(1, 1).await.unwrap().is_none());
    assert!(app.ai().similar_notices(1).await.unwrap().is_empty());
    assert!(app
        .ai()
        .duplicate_notices(&[1])
        .await
        .ok()
        .unwrap()
        .is_empty());
    app.shutdown().await;
}

/// The core is the all-off state: nothing an extension owns is on or running,
/// and no extension's loop exists.
async fn assert_core_only(app: &App) {
    {
        let store = app.store.lock().unwrap();
        for extension in crate::extensions::BUILT_IN {
            assert!(!store.enabled(extension.id).unwrap(), "{}", extension.id);
        }
        assert!(
            !store
                .ai_effective_preferences()
                .unwrap()
                .classification_enabled
        );
        let proactive = store.proactive_effective_settings().unwrap();
        assert!(
            !proactive.scheduler_enabled
                && !proactive.notifications_enabled
                && !proactive.close_to_background
                && !proactive.start_hidden
        );
    }
    let snapshot = app.settings().snapshot().await.unwrap();
    assert_eq!(snapshot.extensions.len(), 14);
    assert!(snapshot.extensions.iter().all(|e| !e.enabled));
    assert!(!app.archive.status().unwrap().running);
    assert!(!app.feed.running());
    assert!(!app.models.busy());
    assert!(app.studium.completion().is_none());
    tokio::time::timeout(Duration::from_secs(1), app.archive.bodies.wait())
        .await
        .expect("a body fetch is running");
    assert!(matches!(app.classifier.status().state, "idle" | "disabled"));
    {
        let loops = app.loops.lock().unwrap();
        assert!(loops.classifier.is_none() && loops.feed.is_none() && loops.mail.is_none());
    }
    assert!(!app.mail.sync.running());
    assert!(!app.proactive.running());
    assert!(!app.studium_notifications.running());
    // No embedding server: its private run directory holds no socket or pid.
    let run = app.data_root.join("run").join("embedding");
    if let Ok(mut entries) = std::fs::read_dir(run) {
        assert!(entries.next().is_none());
    }
}

#[tokio::test]
async fn a_fresh_profile_runs_only_the_core_and_returns_to_it_after_each_extension() {
    let directory = tempfile::tempdir().unwrap();
    let app = open(directory.path()).unwrap();
    app.start(Some(Arc::new(Views::default())));
    assert_core_only(&app).await;

    for extension in crate::extensions::BUILT_IN {
        app.settings()
            .set_extension(extension.id, true)
            .await
            .unwrap();
        app.settings()
            .set_extension(extension.id, false)
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_core_only(&app).await;
    }
    app.shutdown().await;
}

#[test]
fn every_extension_is_declared_once_and_its_links_exist() {
    use crate::extensions::{Loop, Tokens, BUILT_IN};
    assert_eq!(BUILT_IN.len(), 14);
    let mut ids: Vec<_> = BUILT_IN.iter().map(|e| e.id).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), BUILT_IN.len());
    for extension in BUILT_IN {
        // Everything a disable awaits it also signals.
        for work in extension.settles {
            assert!(
                extension.cancels.contains(work),
                "{} settles work it never cancels",
                extension.id
            );
        }
    }
    // Each loop belongs to one extension.
    let owners = [
        (crate::extensions::AI, Loop::Classifier),
        (crate::extensions::NOTICES, Loop::Feed),
        (crate::extensions::PROACTIVE, Loop::Scheduler),
        (crate::extensions::EMAIL, Loop::Mail),
    ];
    for extension in BUILT_IN {
        let owned: Vec<_> = owners
            .iter()
            .filter(|(id, _)| *id == extension.id)
            .map(|(_, which)| *which)
            .collect();
        assert_eq!(extension.runs, owned, "{}", extension.id);
    }
    // The cross-extension links: proactive's disable clears every token kind.
    let clears = |id: &str| crate::extensions::declaration(id).unwrap().clears;
    assert_eq!(
        clears(crate::extensions::PROACTIVE),
        [
            Tokens::StudiumAlerts,
            Tokens::CalendarReminders,
            Tokens::MailNotifications
        ]
    );
    assert_eq!(clears(crate::extensions::STUDIUM), [Tokens::StudiumAlerts]);
    assert_eq!(
        clears(crate::extensions::CALENDAR),
        [Tokens::CalendarReminders]
    );
    assert_eq!(
        clears(crate::extensions::EMAIL),
        [Tokens::MailNotifications]
    );
}

/// A feed transport that holds the sync until it is cancelled, so a feed job
/// is running when shutdown or maintenance asks it to stop.
struct HeldFeed;

impl crate::feed::transport::Transport for HeldFeed {
    async fn get(
        &self,
        _url: &url::Url,
        _limit: u64,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> Result<Vec<u8>, crate::feed::transport::FetchError> {
        crate::job::cancelled(cancel, Duration::from_millis(5)).await;
        Err(crate::feed::transport::FetchError::Cancelled)
    }
}

/// Starts a feed sync that only a cancel can end and returns once it runs.
async fn hold_feed(app: &Arc<App>) -> tokio::task::JoinHandle<Result<bool, String>> {
    let held = app.clone();
    let task =
        tokio::spawn(async move { held.feed.run(&held.store, &held.data_root, &HeldFeed).await });
    while !app.feed.running() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    task
}

/// Once exit has begun, a call that was already on its way must not start an
/// archive job, a body fetch or a feed sync, and admitting a job must not undo
/// the cancellation exit sent.
#[tokio::test]
async fn exit_refuses_jobs_that_arrive_after_it_began() {
    let directory = tempfile::tempdir().unwrap();
    let app = open(directory.path()).unwrap();
    app.shutdown().await;
    let exiting = crate::operation_gate::EXITING;
    assert_eq!(app.archive.reserve().unwrap_err(), exiting);
    assert!(app.archive.cancel_requested());
    assert_eq!(app.archive().fetch_body(1).await.unwrap_err(), exiting);
    assert_eq!(app.archive().fetch_resources(1).await.unwrap_err(), exiting);
    assert_eq!(app.feed().sync().await.unwrap_err(), exiting);
}

// Pins that exit and maintenance each cancel and join a running job. Only the
// feed sync can be held through public API and a fake transport; the archive
// job (needs an eClass login), body fetches (need a stored pending notice) and
// model downloads (need a real catalog download) have no such hook, so a job
// type missing from either list is caught here only for the feed.
#[tokio::test]
async fn shutdown_and_maintenance_leave_no_feed_job_running() {
    let directory = tempfile::tempdir().unwrap();
    let app = Arc::new(open(directory.path()).unwrap());
    // A sync only starts while the notices extension is on.
    crate::storage::with_store(&app.store, |s| {
        s.set_enabled(crate::extensions::NOTICES, true)
    })
    .unwrap();

    let task = hold_feed(&app).await;
    let guard = tokio::time::timeout(Duration::from_secs(10), app.exclusive_maintenance())
        .await
        .expect("maintenance waits for the feed job")
        .unwrap();
    assert!(!app.feed.running());
    assert_eq!(task.await.unwrap(), Ok(true));
    drop(guard);

    let task = hold_feed(&app).await;
    tokio::time::timeout(Duration::from_secs(10), app.shutdown())
        .await
        .expect("shutdown waits for the feed job");
    assert!(!app.feed.running());
    assert_eq!(task.await.unwrap(), Ok(true));
}

fn feed_loop_running(app: &App) -> bool {
    let loops = app.loops.lock().unwrap();
    loops.feed.as_ref().is_some_and(|l| !l.task.is_finished())
}

#[tokio::test]
async fn the_feed_and_scheduler_loops_run_only_while_their_extensions_are_on() {
    use crate::extensions::{NOTICES, PROACTIVE};
    let directory = tempfile::tempdir().unwrap();
    let app = open(directory.path()).unwrap();

    // Before `start` nothing runs, whatever the stored choices.
    app.settings().set_extension(NOTICES, true).await.unwrap();
    app.settings().set_extension(PROACTIVE, true).await.unwrap();
    assert!(!feed_loop_running(&app) && !app.proactive.running());
    app.start(None);
    assert!(feed_loop_running(&app) && app.proactive.running());

    // Each follows its own extension, and a disable returns after its loop
    // ended.
    app.settings().set_extension(NOTICES, false).await.unwrap();
    assert!(app.loops.lock().unwrap().feed.is_none());
    assert!(app.proactive.running());
    app.settings()
        .set_extension(PROACTIVE, false)
        .await
        .unwrap();
    assert!(!app.proactive.running());
    app.settings().set_extension(NOTICES, true).await.unwrap();
    assert!(feed_loop_running(&app) && !app.proactive.running());

    // An enable that comes while a stopped loop still winds down starts a
    // new one, and the old one still ends.
    crate::storage::with_store(&app.store, |s| s.set_enabled(PROACTIVE, true)).unwrap();
    assert!(app.proactive.start().unwrap().is_none());
    crate::storage::with_store(&app.store, |s| s.set_enabled(PROACTIVE, false)).unwrap();
    let stopping = app.proactive.start().unwrap().expect("a running loop");
    crate::storage::with_store(&app.store, |s| s.set_enabled(PROACTIVE, true)).unwrap();
    assert!(app.proactive.start().unwrap().is_none());
    assert!(app.proactive.running());
    tokio::time::timeout(Duration::from_secs(5), stopping)
        .await
        .expect("the stopped loop ends")
        .unwrap();
    assert!(app.proactive.running());
    app.settings()
        .set_extension(PROACTIVE, false)
        .await
        .unwrap();
    assert!(!app.proactive.running());

    // Maintenance stops the scheduler; its guard restarts it only while
    // `proactive` is on.
    drop(app.exclusive_maintenance().await.unwrap());
    assert!(!app.proactive.running());
    app.settings().set_extension(PROACTIVE, true).await.unwrap();
    let guard = app.exclusive_maintenance().await.unwrap();
    assert!(!app.proactive.running());
    drop(guard);
    assert!(app.proactive.running());
    assert!(feed_loop_running(&app));

    // Exit ends both, and nothing restarts them.
    app.shutdown().await;
    assert!(app.loops.lock().unwrap().feed.is_none());
    assert!(!app.proactive.running());
    assert!(app.proactive.start().unwrap().is_none());
    assert!(!app.proactive.running());
}

/// Before `App::start` nothing runs the scheduler, not even the end of a
/// backup's maintenance or the resume after a cancelled one (#774).
#[tokio::test]
async fn maintenance_does_not_start_the_scheduler_before_the_app_starts() {
    let directory = tempfile::tempdir().unwrap();
    let app = open(directory.path()).unwrap();
    app.settings()
        .set_extension(crate::extensions::PROACTIVE, true)
        .await
        .unwrap();
    assert!(!app.proactive.running());
    drop(app.exclusive_maintenance().await.unwrap());
    assert!(!app.proactive.running(), "started by the maintenance guard");
    tokio::time::timeout(
        Duration::from_secs(5),
        app.proactive.clone().resume_after_quiesce(),
    )
    .await
    .expect("nothing to wait for");
    assert!(!app.proactive.running(), "started by the resume step");
    app.start(None);
    assert!(app.proactive.running());
    app.shutdown().await;
}

/// A maintenance call dropped before it quiesced the scheduler still runs
/// its resume step, which must not wait for a loop nobody asked to stop.
#[tokio::test]
async fn resuming_a_scheduler_that_was_never_quiesced_returns() {
    let directory = tempfile::tempdir().unwrap();
    let app = open(directory.path()).unwrap();
    app.settings()
        .set_extension(crate::extensions::PROACTIVE, true)
        .await
        .unwrap();
    app.start(None);
    assert!(app.proactive.running());
    tokio::time::timeout(
        Duration::from_secs(5),
        app.proactive.clone().resume_after_quiesce(),
    )
    .await
    .expect("nothing to wait for");
    assert!(app.proactive.running());
    app.shutdown().await;
}

/// Before `App::start` nothing runs the seat-alert receiver: not turning on
/// Studium and `proactive`, the end of a maintenance or the resume after a
/// cancelled one (#776).
#[tokio::test]
async fn seat_alerts_are_not_received_before_the_app_starts() {
    use crate::extensions::PROACTIVE;
    let directory = tempfile::tempdir().unwrap();
    let app = open(directory.path()).unwrap();
    app.settings().set_extension(STUDIUM, true).await.unwrap();
    app.settings().set_extension(PROACTIVE, true).await.unwrap();
    assert!(!app.studium_notifications.running(), "started by an enable");
    drop(app.exclusive_maintenance().await.unwrap());
    assert!(
        !app.studium_notifications.running(),
        "started by the maintenance guard"
    );
    app.studium_notifications.resume_after_quiesce().await;
    assert!(
        !app.studium_notifications.running(),
        "started by the resume step"
    );
    app.start(None);
    assert!(app.studium_notifications.running());
    app.shutdown().await;
}

#[tokio::test]
async fn seat_alerts_are_received_only_while_studium_and_proactive_are_on() {
    use crate::extensions::PROACTIVE;
    let directory = tempfile::tempdir().unwrap();
    let app = open(directory.path()).unwrap();
    app.start(None);
    assert!(!app.studium_notifications.running());

    app.settings().set_extension(STUDIUM, true).await.unwrap();
    assert!(!app.studium_notifications.running());
    app.settings().set_extension(PROACTIVE, true).await.unwrap();
    assert!(app.studium_notifications.running());

    // Maintenance pauses it; the guard restarts it while both are on.
    let guard = app.exclusive_maintenance().await.unwrap();
    assert!(!app.studium_notifications.running());
    drop(guard);
    assert!(app.studium_notifications.running());

    // Either one turned off stops it, and its return alone does not restart
    // it while the other is off.
    app.settings().set_extension(STUDIUM, false).await.unwrap();
    assert!(!app.studium_notifications.running());
    app.settings()
        .set_extension(PROACTIVE, false)
        .await
        .unwrap();
    app.settings().set_extension(STUDIUM, true).await.unwrap();
    assert!(!app.studium_notifications.running());
    drop(app.exclusive_maintenance().await.unwrap());
    assert!(!app.studium_notifications.running());
    app.settings().set_extension(PROACTIVE, true).await.unwrap();
    assert!(app.studium_notifications.running());
    app.shutdown().await;
    assert!(!app.studium_notifications.running());
}

#[tokio::test]
async fn personalization_opens_its_list_and_pane_only_while_recommendations_is_on() {
    use crate::extensions::RECOMMENDATIONS;
    use crate::storage::personalization::{PersonalInterestInput, PersonalizationProfile};
    let directory = tempfile::tempdir().unwrap();
    let app = open(directory.path()).unwrap();
    let off = |error: String| assert_eq!(error, "나를 위한 소식 확장 기능이 꺼져 있습니다.");
    let profile = PersonalizationProfile {
        department: "컴퓨터공학과".into(),
        study_level: "undergraduate".into(),
    };
    let interest = || PersonalInterestInput {
        id: None,
        name: "장학".into(),
        aliases: vec!["scholarship".into()],
        priority: 3,
        polarity: "positive".into(),
    };

    let personalization = app.personalization();
    off(personalization.snapshot().await.err().unwrap());
    off(personalization
        .save_profile(profile.clone())
        .await
        .err()
        .unwrap());
    off(personalization
        .save_interest(interest())
        .await
        .err()
        .unwrap());
    off(personalization.remove_interest(1).await.err().unwrap());
    off(personalization.set_learning(false).await.err().unwrap());
    off(personalization.reset().await.err().unwrap());
    off(personalization.recommendations(8).await.err().unwrap());
    // The reader's feedback is core: these reach the store, which knows no
    // notice 1.
    assert_eq!(personalization.feedback(1).await.unwrap(), None);
    assert_eq!(
        personalization
            .set_feedback(1, Some("interested".into()))
            .await
            .unwrap_err(),
        "보관된 항목을 찾을 수 없습니다."
    );

    app.settings()
        .set_extension(RECOMMENDATIONS, true)
        .await
        .unwrap();
    let personalization = app.personalization();
    personalization.save_profile(profile.clone()).await.unwrap();
    let saved = personalization.save_interest(interest()).await.unwrap();
    assert_eq!(saved.interests.len(), 1);
    assert!(personalization
        .recommendations(8)
        .await
        .unwrap()
        .items
        .is_empty());
    app.shutdown().await;
    drop(app);

    let app = open(directory.path()).unwrap();
    let reopened = app.personalization().snapshot().await.unwrap();
    assert_eq!(reopened.profile.department, "컴퓨터공학과");
    assert_eq!(reopened.interests[0].name, "장학");
    let reset = app.personalization().reset().await.unwrap();
    assert!(reset.interests.is_empty());
    app.shutdown().await;
}

// `authorization` and `request_permission` are called only while the
// extension is off: on, they would ask the test process's OS.
#[tokio::test]
async fn proactive_opens_only_while_its_extension_is_on_and_keeps_lifecycle_settings() {
    use crate::extensions::PROACTIVE;
    let directory = tempfile::tempdir().unwrap();
    let app = open(directory.path()).unwrap();
    let off = |error: String| assert_eq!(error, "알림·백그라운드 확장 기능이 꺼져 있습니다.");

    let proactive = app.proactive();
    off(proactive.snapshot().await.err().unwrap());
    let settings = crate::storage::with_store(&app.store, |s| s.proactive_settings()).unwrap();
    off(proactive.save(settings.clone()).await.err().unwrap());
    off(proactive.history(None).await.err().unwrap());
    off(proactive.clear_history().await.err().unwrap());
    off(proactive.authorization().await.unwrap_err());
    off(proactive.request_permission().await.err().unwrap());

    app.settings().set_extension(PROACTIVE, true).await.unwrap();
    let proactive = app.proactive();
    assert!(proactive
        .snapshot()
        .await
        .unwrap()
        .pending_activation
        .is_none());
    let mut changed = settings.clone();
    changed.notifications_enabled = true;
    changed.launch_at_login = true;
    changed.close_to_background = true;
    let saved = proactive.save(changed).await.unwrap();
    assert!(saved.settings.notifications_enabled);
    // Lifecycle switches have their own commands.
    assert!(!saved.settings.launch_at_login && !saved.settings.close_to_background);
    assert!(proactive.history(Some(5)).await.unwrap().is_empty());
    assert!(proactive.clear_history().await.unwrap().history.is_empty());
    app.shutdown().await;
    drop(app);

    let app = open(directory.path()).unwrap();
    let reopened = app.proactive().snapshot().await.unwrap();
    assert!(reopened.settings.notifications_enabled && !reopened.settings.launch_at_login);
    app.shutdown().await;
}

#[tokio::test]
async fn source_check_interval_follows_the_scheduler_and_the_sources_task() {
    use crate::{extensions::PROACTIVE, storage::proactive::ProactiveTaskInput};
    let directory = tempfile::tempdir().unwrap();
    let app = open(directory.path()).unwrap();
    let proactive = app.proactive();
    assert_eq!(
        proactive
            .source_check_interval("cybercampus")
            .await
            .unwrap_err(),
        "알림·백그라운드 확장 기능이 꺼져 있습니다."
    );
    app.settings().set_extension(PROACTIVE, true).await.unwrap();
    let save_task = |enabled| {
        crate::storage::with_store(&app.store, |s| {
            s.proactive_save_task(&ProactiveTaskInput {
                task_id: "source:cybercampus".into(),
                interval_minutes: 60,
                enabled,
            })
            .map(|_| ())
        })
        .unwrap()
    };
    save_task(true);
    // The scheduler is off on a new profile.
    assert_eq!(
        proactive
            .source_check_interval("cybercampus")
            .await
            .unwrap(),
        None
    );
    let mut settings = crate::storage::with_store(&app.store, |s| s.proactive_settings()).unwrap();
    settings.scheduler_enabled = true;
    proactive.save(settings.clone()).await.unwrap();
    assert_eq!(
        proactive
            .source_check_interval("cybercampus")
            .await
            .unwrap(),
        Some(60)
    );
    // Another source has no task.
    assert_eq!(
        proactive
            .source_check_interval("sogang-academic")
            .await
            .unwrap(),
        None
    );
    settings.scheduler_paused = true;
    proactive.save(settings.clone()).await.unwrap();
    assert_eq!(
        proactive
            .source_check_interval("cybercampus")
            .await
            .unwrap(),
        None
    );
    settings.scheduler_paused = false;
    proactive.save(settings).await.unwrap();
    save_task(false);
    assert_eq!(
        proactive
            .source_check_interval("cybercampus")
            .await
            .unwrap(),
        None
    );
    app.shutdown().await;
}

// A loop that `running` reports right after a start has not yet ticked; a
// restarted loop that inherited the old stop signal ends at its first tick.
#[tokio::test]
async fn the_scheduler_keeps_running_after_maintenance_and_a_re_enable() {
    use crate::extensions::PROACTIVE;
    let directory = tempfile::tempdir().unwrap();
    let app = open(directory.path()).unwrap();
    app.settings().set_extension(PROACTIVE, true).await.unwrap();
    app.start(None);
    let ticked = || tokio::time::sleep(Duration::from_millis(200));
    ticked().await;
    assert!(app.proactive.running());

    drop(app.exclusive_maintenance().await.unwrap());
    ticked().await;
    assert!(app.proactive.running(), "stopped after maintenance");

    app.settings()
        .set_extension(PROACTIVE, false)
        .await
        .unwrap();
    app.settings().set_extension(PROACTIVE, true).await.unwrap();
    ticked().await;
    assert!(app.proactive.running(), "stopped after a re-enable");
    app.shutdown().await;
}

#[tokio::test]
async fn cybercampus_opens_only_while_its_extension_is_on_and_a_login_can_always_be_forgotten() {
    use crate::{archive::cybercampus::credentials::Credentials, extensions::CYBERCAMPUS};
    let directory = tempfile::tempdir().unwrap();
    let app = open(directory.path()).unwrap();
    let off = |error: String| assert_eq!(error, "사이버캠퍼스 확장 기능이 꺼져 있습니다.");
    let login = Credentials::new("20201234", "secret").unwrap();
    app.archive.cybercampus.vault.save(&login).unwrap();

    let cybercampus = app.cybercampus();
    off(cybercampus.status().await.unwrap_err());
    off(cybercampus.courses().await.unwrap_err());
    off(cybercampus.tasks().await.unwrap_err());
    off(cybercampus.ta_courses().await.unwrap_err());
    off(cybercampus.set_ta_courses(true).await.unwrap_err());
    assert_eq!(
        cybercampus
            .save_login("20201234", "secret")
            .await
            .unwrap_err(),
        "사이버캠퍼스 확장 기능을 먼저 켜 주세요."
    );

    app.settings()
        .set_extension(CYBERCAMPUS, true)
        .await
        .unwrap();
    let cybercampus = app.cybercampus();
    let status = cybercampus.status().await.unwrap();
    assert_eq!(status.id.as_deref(), Some("20201234"));
    assert!(!status.rejected && status.courses.is_empty());
    assert!(cybercampus.courses().await.unwrap().is_empty());
    assert!(cybercampus.tasks().await.unwrap().is_empty());
    assert!(!cybercampus.ta_courses().await.unwrap(), "off by default");
    cybercampus.set_ta_courses(true).await.unwrap();
    assert!(cybercampus.ta_courses().await.unwrap());
    cybercampus.set_ta_courses(false).await.unwrap();
    assert!(!cybercampus.ta_courses().await.unwrap());

    // Removing the credential works with the extension off too.
    app.settings()
        .set_extension(CYBERCAMPUS, false)
        .await
        .unwrap();
    assert_eq!(app.cybercampus().forget_login().await.unwrap().id, None);
    assert_eq!(app.archive.cybercampus.vault.load().unwrap(), None);
    app.shutdown().await;
}

#[tokio::test]
async fn the_feed_status_opens_only_while_notices_is_on() {
    use crate::extensions::NOTICES;
    let directory = tempfile::tempdir().unwrap();
    let app = open(directory.path()).unwrap();
    let off = |error: String| assert_eq!(error, "서강대학교 공지 확장 기능이 꺼져 있습니다.");

    off(app.feed().status().await.unwrap_err());
    off(app.feed().sync().await.unwrap_err());
    assert!(!app.feed.running());

    // A sync now would reach the live feed; the status read is enough.
    app.settings().set_extension(NOTICES, true).await.unwrap();
    let status = app.feed().status().await.unwrap();
    assert!(!status.running && status.checked_at.is_none());
    app.shutdown().await;
}

#[tokio::test]
async fn a_backup_restored_through_the_app_exits_once_and_the_next_launch_reports_it() {
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("profile.rhythm-backup");
    let app = open(directory.path()).unwrap();
    assert!(app.backup().restore_outcome().is_none());
    app.backup().restore_support().unwrap();
    let theme = |theme: &str| {
        let theme = theme.to_owned();
        let app = &app;
        async move {
            let mut settings = app.settings().snapshot().await.unwrap().settings;
            settings.theme = theme;
            app.settings().save(settings).await.unwrap();
        }
    };
    theme("dark").await;
    app.backup()
        .create(file.clone(), "app-backup".into())
        .await
        .unwrap();
    app.backup()
        .inspect(file.clone(), "app-inspect".into())
        .await
        .unwrap();
    theme("light").await;

    let exits = Arc::new(AtomicUsize::new(0));
    let counted = exits.clone();
    let exit = move || {
        counted.fetch_add(1, Ordering::AcqRel);
    };
    assert_eq!(
        app.backup()
            .restore(file.clone(), false, "app-unconfirmed".into(), exit.clone())
            .await
            .unwrap_err(),
        "복원을 시작하려면 확인이 필요합니다."
    );
    assert_eq!(count(&exits), 0);
    app.backup()
        .restore(file, true, "app-restore".into(), exit)
        .await
        .unwrap();
    assert_eq!(count(&exits), 1);
    // Maintenance stays closed until the process exits: new work is refused.
    assert!(app.operation_gate.ensure_open().is_err());
    assert!(app.settings().snapshot().await.is_err());
    tokio::time::timeout(Duration::from_secs(10), app.shutdown())
        .await
        .expect("shutdown waits for nothing the restore holds");
    drop(app);
    let journal = directory
        .path()
        .join("data")
        .join(".rhythm-restore-journal.json");
    assert!(journal.exists());

    // The held maintenance guard keeps the database open until the process
    // exits, and Windows cannot move an open file, so reopening in this
    // process works only off Windows; `backup::tests` covers the next launch
    // there.
    #[cfg(not(windows))]
    {
        let app = open(directory.path()).unwrap();
        assert!(app.backup().restore_outcome().is_some());
        assert_eq!(
            app.settings().snapshot().await.unwrap().settings.theme,
            "dark"
        );
        app.shutdown().await;
    }
}

#[tokio::test]
async fn a_store_that_cannot_be_locked_gives_one_message_on_every_handle() {
    let directory = tempfile::tempdir().unwrap();
    let app = open(directory.path()).unwrap();
    // A panic while the lock is held poisons it.
    let store = app.store.clone();
    let _ = std::thread::spawn(move || {
        let _guard = store.lock().unwrap();
        panic!("poison the store");
    })
    .join();
    assert!(app.store.is_poisoned());

    fn locked<T>(result: Result<T, String>) {
        assert_eq!(result.err().unwrap(), "저장소에 접근할 수 없습니다.");
    }
    // The lock comes before any extension check, so every one is refused
    // the same way while its extension is off too.
    locked(app.settings().snapshot().await);
    locked(app.settings().proactive().await);
    locked(app.settings().update_check());
    locked(app.settings().set_extension(STUDIUM, true).await);
    locked(app.studium().snapshot().await);
    locked(app.studium().start().await);
    locked(app.studium().automatic_start().await);
    locked(app.ai().snapshot().await);
    locked(app.meals().weeks().await);
    locked(app.dday().list().await);
    locked(app.cybercampus().tasks().await);
    locked(app.proactive().snapshot().await);
    locked(app.personalization().snapshot().await);
    locked(app.feed().status().await);
}
