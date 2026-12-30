//! The agent CLI against a temporary profile: no window, network request or
//! embedding server.
use super::*;
use crate::{
    app::{Config, OpenError},
    cli::{MAX_BODY, MAX_MAIL_BODY},
    shell::Shell,
    storage::{
        calendar::TodoInput,
        cybercampus::{CourseInput, TaskInput},
        personalization::PersonalInterestInput,
    },
};
use std::{
    path::Path,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
};
use tokio::runtime::Handle;

/// Counts every request to show the main window; the CLI must make none.
#[derive(Default)]
struct CountingShell(AtomicUsize);

impl Shell for CountingShell {
    fn run_on_main_thread(&self, task: Box<dyn FnOnce() + Send>) -> Result<(), String> {
        task();
        Ok(())
    }
    fn show_main_window(&self) -> Result<(), String> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

struct Fixture {
    _directory: tempfile::TempDir,
    shell: Arc<CountingShell>,
    app: App,
}

impl Fixture {
    async fn new(extensions: &[&str]) -> Self {
        let directory = tempfile::tempdir().unwrap();
        let shell = Arc::new(CountingShell::default());
        let app = open(directory.path(), shell.clone()).unwrap();
        for id in extensions {
            app.settings().set_extension(id, true).await.unwrap();
        }
        Self {
            _directory: directory,
            shell,
            app,
        }
    }

    async fn ask(&self, command: Command) -> (i32, Value) {
        self.ask_raw(command.request().as_bytes()).await
    }

    async fn ask_raw(&self, request: &[u8]) -> (i32, Value) {
        let reply = self.app.cli().respond_at(request, now()).await;
        (
            reply.exit_code(),
            serde_json::from_str(reply.json()).unwrap(),
        )
    }

    async fn data(&self, command: Command) -> Value {
        let (code, reply) = self.ask(command).await;
        assert_eq!(code, 0, "{reply}");
        reply["data"].clone()
    }

    async fn data_at(&self, command: Command, now: ZonedDateTime) -> Value {
        let reply = self
            .app
            .cli()
            .respond_at(command.request().as_bytes(), now)
            .await;
        let code = reply.exit_code();
        let reply: Value = serde_json::from_str(reply.json()).unwrap();
        assert_eq!(code, 0, "{reply}");
        reply["data"].clone()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        assert_eq!(
            self.shell.0.load(Ordering::SeqCst),
            0,
            "a CLI reply showed the window"
        );
    }
}

/// The feed loop starts with the notices extension; its first sync is put
/// off so that no test sends a request.
fn open(root: &Path, shell: Arc<CountingShell>) -> Result<App, OpenError> {
    let app = App::open_in_dir(
        root.join("data"),
        &root.join("resources"),
        Config {
            identifier: "io.github.hiyabye.rhythm.test".into(),
            user_agent: "Rhythm/test",
            updater: None,
            runtime: Handle::current(),
            shell,
        },
    )?;
    app.feed.postpone();
    Ok(app)
}

/// Monday 2026-12-14, 09:00 in Korea.
fn now() -> ZonedDateTime {
    "2026-12-14T09:00:00+09:00"
        .parse::<Timestamp>()
        .unwrap()
        .to_zoned_datetime(jiff::tz::TimeZone::fixed(KST))
}

fn off(name: &str) -> Value {
    json!({ "disabled": true, "message": format!("{name} 확장 기능이 꺼져 있습니다.") })
}

fn every_command() -> [Command; 9] {
    [
        Command::Today,
        Command::Tasks,
        Command::Calendar {
            from: "2026-12-01".into(),
            to: "2026-12-31".into(),
        },
        Command::Notices {
            since: None,
            limit: None,
        },
        Command::Notice { id: 1 },
        Command::Interests,
        Command::Meals,
        Command::Mails { limit: None },
        Command::Mail { id: 1 },
    ]
}

#[tokio::test]
async fn every_request_needs_the_cli_extension() {
    let fixture = Fixture::new(&[]).await;
    let refused = json!({
        "schema": 1,
        "error": {"code": "extension_off", "message": "AI 에이전트 연결 확장 기능이 꺼져 있습니다."},
    });
    for command in every_command() {
        assert_eq!(fixture.ask(command).await, (1, refused.clone()));
    }
    // Checked before the request is read, so nothing else is revealed.
    assert_eq!(fixture.ask_raw(b"not json").await, (1, refused));
}

#[tokio::test]
async fn today_marks_each_part_whose_extension_is_off() {
    let fixture = Fixture::new(&[CLI]).await;
    assert_eq!(
        fixture.ask(Command::Today).await,
        (
            0,
            json!({
                "schema": 1,
                "generated_at": "2026-12-14T09:00:00+09:00",
                "freshness": {"feed_synced_at": null, "cybercampus_synced_at": null},
                "data": {
                    "date": "2026-12-14",
                    "recommendations": off("나를 위한 소식"),
                    "unread_notices": off("서강대학교 공지"),
                    "tasks": off("사이버캠퍼스"),
                    "todos": off("캘린더"),
                    "notice_dates": off("캘린더"),
                    "meals": off("식단"),
                },
            })
        )
    );
    for (command, name) in [
        (Command::Tasks, "사이버캠퍼스"),
        (Command::Interests, "나를 위한 소식"),
        (Command::Meals, "식단"),
        (
            Command::Notices {
                since: None,
                limit: None,
            },
            "서강대학교 공지",
        ),
    ] {
        let (code, reply) = fixture.ask(command).await;
        assert_eq!(code, 1);
        assert_eq!(
            reply["error"],
            json!({"code": "extension_off", "message": format!("{name} 확장 기능이 꺼져 있습니다.")})
        );
    }
    let (code, reply) = fixture
        .ask(Command::Calendar {
            from: "2026-12-01".into(),
            to: "2026-12-31".into(),
        })
        .await;
    assert_eq!(
        (code, &reply["error"]["code"]),
        (1, &json!("extension_off"))
    );
    // The reader is core, so a missing notice is not found rather than off.
    let (code, reply) = fixture.ask(Command::Notice { id: 999 }).await;
    assert_eq!(
        (code, reply["error"].clone()),
        (
            1,
            json!({"code": "not_found", "message": "보관된 공지를 찾을 수 없습니다."})
        )
    );
    let (code, reply) = fixture
        .ask_raw(br#"{"schema":1,"command":"mark_read"}"#)
        .await;
    assert_eq!(
        (code, reply["error"].clone()),
        (
            2,
            json!({"code": "invalid", "message": "알 수 없는 명령입니다."})
        )
    );
}

#[tokio::test]
async fn notices_are_listed_and_read_without_changing_their_state() {
    const SOURCE: &str = "sogang-academic";
    let fixture = Fixture::new(&[CLI, NOTICES]).await;
    let app = &fixture.app;
    let group = with_store(app.store_for_test(), |s| {
        Ok(s.source(SOURCE)?.definition.group.unwrap())
    })
    .unwrap();
    app.archive().set_group(&group, true).await.unwrap();
    app.archive().subscribe(SOURCE, true).await.unwrap();
    let id = with_store(app.store_for_test(), |s| {
        s.feed_notice_for_test(SOURCE, "551637", "수강 안내", "수강 신청 요약", false)
    })
    .unwrap();
    let before = app.archive().document(id, None).await.unwrap();
    let listed = json!({
        "id": id,
        "title": "수강 안내",
        "source": before.item.source_name,
        "category": null,
        "published_at": "2026-11-20",
        "unread": !before.item.is_read,
        "saved": false,
        "snippet": before.item.snippet,
    });

    let all = Command::Notices {
        since: None,
        limit: None,
    };
    assert_eq!(
        fixture.data(all.clone()).await,
        json!({"items": [listed.clone()], "more": false})
    );
    let since = |day: &str| Command::Notices {
        since: Some(day.into()),
        limit: Some(1),
    };
    assert_eq!(
        fixture.data(since("2026-11-20")).await,
        json!({"items": [listed.clone()], "more": false})
    );
    assert_eq!(
        fixture.data(since("2026-11-21")).await,
        json!({"items": [], "more": false})
    );
    assert_eq!(
        fixture.data(Command::Notice { id }).await,
        json!({
            "notice": listed,
            "url": before.canonical_url,
            "trashed": false,
            "removed": false,
            "summary_only": before.summary_only,
            "body": before.body_text,
            "body_truncated": false,
            "dates": [],
            "attachments": [],
        })
    );
    let today = fixture.data(Command::Today).await;
    let unread: Vec<Value> = if before.item.is_read {
        Vec::new()
    } else {
        vec![listed]
    };
    assert_eq!(
        today["unread_notices"],
        json!({"items": unread, "total": unread.len()})
    );

    // Reading through the CLI marks nothing read or saved.
    let after = app.archive().document(id, None).await.unwrap();
    assert_eq!(
        (after.item.is_read, after.item.saved),
        (before.item.is_read, before.item.saved)
    );
}

#[tokio::test]
async fn today_lists_open_tasks_and_todos_of_the_coming_week() {
    let fixture = Fixture::new(&[CLI, CYBERCAMPUS, CALENDAR]).await;
    let app = &fixture.app;
    let task = |item: &str, due: &str, submitted: Option<&str>| TaskInput {
        category: "report".into(),
        item_id: item.into(),
        label: "과제".into(),
        title: format!("과제 {item}"),
        due_at: Some(due.into()),
        submitted_at: submitted.map(str::to_owned),
        ..TaskInput::default()
    };
    with_store(app.store_for_test(), |s| {
        s.cybercampus_set_courses(
            &[CourseInput {
                key: "K1".into(),
                name: "운영체제".into(),
                year: 2026,
                term: "2".into(),
                assistant: false,
            }],
            true,
        )?;
        s.cybercampus_replace_tasks(
            "K1",
            &[
                task("1", "2026-12-16T23:59", None),
                task("2", "2026-12-25T23:59", None),
                task("3", "2026-12-10T23:59", None),
                task("4", "2026-12-15T23:59", Some("2026-12-12T10:00")),
            ],
        )
    })
    .unwrap();
    let calendar = app.calendar();
    let todo = |title: &str, day: &str, time: Option<&str>| TodoInput {
        title: title.into(),
        day: day.into(),
        time: time.map(str::to_owned),
        ..TodoInput::default()
    };
    let open = calendar
        .create_todo(&todo("장학금 서류", "2026-12-15", Some("10:00")))
        .await
        .unwrap();
    let done = calendar
        .create_todo(&todo("세미나", "2026-12-16", None))
        .await
        .unwrap();
    calendar.set_todo_done(done.id, true).await.unwrap();
    calendar
        .create_todo(&todo("방학", "2026-12-24", None))
        .await
        .unwrap();

    let listed = |item: &str, due: &str, submitted: Option<&str>, open: bool| {
        json!({
            "course": "운영체제",
            "title": format!("과제 {item}"),
            "category": "report",
            "label": "과제",
            "week": null,
            "opens_at": null,
            "due_at": due,
            "late_due_at": null,
            "status": null,
            "submitted_at": submitted,
            "open": open,
        })
    };
    let todo_json = |todo: &CalendarTodo| {
        json!({
            "id": todo.id,
            "title": todo.title,
            "day": todo.day,
            "time": todo.time,
            "memo": "",
            "done": todo.done,
            "notice_id": null,
        })
    };
    let today = fixture.data(Command::Today).await;
    assert_eq!(
        today["tasks"],
        json!({"items": [listed("1", "2026-12-16T23:59", None, true)]})
    );
    assert_eq!(today["todos"], json!({"items": [todo_json(&open)]}));
    assert_eq!(
        today["notice_dates"],
        json!({"items": [], "all_deadlines": false, "academic_events": []})
    );

    let tasks = fixture.data(Command::Tasks).await;
    assert_eq!(tasks["items"].as_array().unwrap().len(), 4);
    assert_eq!(
        tasks["items"][0],
        listed("3", "2026-12-10T23:59", None, false)
    );

    let range = fixture
        .data(Command::Calendar {
            from: "2026-12-15".into(),
            to: "2026-12-20".into(),
        })
        .await;
    let done = calendar
        .todos("2026-12-16", "2026-12-16")
        .await
        .unwrap()
        .remove(0);
    assert_eq!(
        range,
        json!({
            "from": "2026-12-15",
            "to": "2026-12-20",
            "todos": {"items": [todo_json(&open), todo_json(&done)]},
            "tasks": {"items": [
                listed("4", "2026-12-15T23:59", Some("2026-12-12T10:00"), false),
                listed("1", "2026-12-16T23:59", None, true),
            ]},
            "notice_dates": {"items": [], "all_deadlines": false, "academic_events": []},
        })
    );
}

#[tokio::test]
async fn meals_follow_the_korean_day() {
    use rhythm_feed::record::{Meal, MealCell, MealDay, MealStatus, MealWeek};
    let fixture = Fixture::new(&[CLI, MEALS]).await;
    // Keep the seed inside feed retention while testing a Monday in Korea
    // that is still Sunday in UTC.
    let today = KST.to_datetime(Timestamp::now()).date();
    let monday = today - i64::from(today.weekday().to_monday_zero_offset()).days();
    let now = KST
        .to_timestamp(monday.at(0, 30, 0, 0))
        .unwrap()
        .to_zoned_datetime(jiff::tz::TimeZone::fixed(jiff::tz::Offset::UTC));
    let meal = |items: &[&str]| Meal {
        status: if items.is_empty() {
            MealCell::Unknown
        } else {
            MealCell::Available
        },
        items: items.iter().map(|item| item.to_string()).collect(),
        time: None,
    };
    let days: Vec<MealDay> = (0..7)
        .map(|offset| MealDay {
            day: (monday + offset.days()).to_string(),
            breakfast_korean: meal(&["미역국"]),
            breakfast_simple: meal(&[]),
            cup_rice: meal(&[]),
            dinner: meal(&["제육볶음"]),
        })
        .collect();
    let week = MealWeek {
        week: monday.to_string(),
        source_id: "dorm-menu".into(),
        external_id: "1".into(),
        image_url: "https://new-cms.sogang.ac.kr/menu.jpg".into(),
        status: MealStatus::Ok,
        low_resolution: false,
        days: days.clone(),
        breakfast_common: Some(meal(&["시리얼"])),
        drinks: Some(meal(&["우유"])),
    };
    with_store(fixture.app.store_for_test(), |s| s.meal_week_for_test(week)).unwrap();

    let today = fixture.data_at(Command::Today, now.clone()).await;
    assert_eq!(
        today["meals"],
        json!({
            "day": monday.to_string(),
            "menu": days[0],
            "low_resolution": false,
            "image_url": "https://new-cms.sogang.ac.kr/menu.jpg",
        })
    );
    let meals = fixture.data_at(Command::Meals, now).await;
    assert_eq!(meals["today"], monday.to_string());
    assert_eq!(meals["weeks"][0]["days"], json!(days));
}

#[tokio::test]
async fn interests_list_the_profile_and_terms() {
    let fixture = Fixture::new(&[CLI, RECOMMENDATIONS]).await;
    let saved = fixture
        .app
        .personalization()
        .save_interest(PersonalInterestInput {
            id: None,
            name: "장학금".into(),
            aliases: vec!["scholarship".into()],
            priority: 3,
            polarity: "positive".into(),
        })
        .await
        .unwrap();
    let interests = fixture.data(Command::Interests).await;
    // Learning starts on in a new profile.
    assert_eq!(interests["learning"], json!(true));
    let items = interests["items"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["name"], "장학금");
    // The store adds its own aliases; the reply shows what it keeps.
    assert_eq!(items[0]["aliases"], json!(saved.interests[0].aliases));
    assert!(items[0]["aliases"]
        .as_array()
        .unwrap()
        .contains(&json!("scholarship")));
    assert_eq!(items[0]["polarity"], "positive");
    assert!(interests["profile"].is_object());
    // The retired university field keeps its schema-1 key, always empty.
    assert_eq!(interests["profile"]["university"], json!(""));
    assert!(interests["profile"]["department"].is_string());
    assert!(interests["profile"]["study_level"].is_string());
    let today = fixture.data(Command::Today).await;
    assert_eq!(today["recommendations"]["items"], json!([]));
}

/// The reasons reach the agent as the app words them (D1, #742): field
/// names stay, the Korean text follows the glossary.
#[tokio::test]
async fn a_recommendation_carries_its_reasons() {
    const SOURCE: &str = "sogang-academic";
    let fixture = Fixture::new(&[CLI, NOTICES, RECOMMENDATIONS]).await;
    let app = &fixture.app;
    let group = with_store(app.store_for_test(), |s| {
        Ok(s.source(SOURCE)?.definition.group.unwrap())
    })
    .unwrap();
    app.archive().set_group(&group, true).await.unwrap();
    app.archive().subscribe(SOURCE, true).await.unwrap();
    let id = with_store(app.store_for_test(), |s| {
        s.feed_notice_for_test(
            SOURCE,
            "551700",
            "장학금 신청 안내",
            "장학금 신청 요약",
            false,
        )
    })
    .unwrap();
    app.personalization()
        .save_interest(PersonalInterestInput {
            id: None,
            name: "장학금".into(),
            aliases: Vec::new(),
            priority: 3,
            polarity: "positive".into(),
        })
        .await
        .unwrap();
    let item = app.archive().document(id, None).await.unwrap().item;
    let today = fixture.data(Command::Today).await;
    assert_eq!(
        today["recommendations"],
        json!({
            "items": [{
                "id": id,
                "title": "장학금 신청 안내",
                "source": item.source_name,
                "category": null,
                "published_at": "2026-11-20",
                "unread": !item.is_read,
                "saved": false,
                "snippet": item.snippet,
                "reasons": ["관심사 ‘장학금’에 맞는 공지"],
            }],
            "has_preferences": true,
        })
    );
}

#[test]
fn a_long_body_is_cut_at_a_character_boundary() {
    let body = "가".repeat(MAX_BODY / 3 + 1);
    let (cut, truncated) = bounded(&body, MAX_BODY);
    assert!(truncated && cut.len() <= MAX_BODY && body.starts_with(cut));
    assert_eq!(cut.chars().count(), MAX_BODY / 3);
    assert_eq!(bounded("짧은 글", MAX_BODY), ("짧은 글", false));
}

/// One Gmail account with an INBOX and a Sent folder (Korean name) and three
/// stored messages; returns their ids, oldest first.
fn seed_mail(app: &App) -> [i64; 3] {
    use crate::mail::{
        parse::{Attachment, Parsed},
        session::{Folder, Meta, Role},
    };
    use crate::storage::mail::NewMessage;
    let folder = |name: &str, role| Folder {
        name: name.into(),
        delimiter: Some("/".into()),
        role: Some(role),
        selectable: true,
    };
    let message = |uid: u32, time: i64, subject: &str, body: String, flags: &[&str]| NewMessage {
        meta: Meta {
            uid,
            flags: flags.iter().map(|f| f.to_string()).collect(),
            internal_date: Some(time),
            size: 1_234,
        },
        parsed: Parsed {
            message_id: Some(format!("{uid}@example.com")),
            subject: subject.into(),
            from: "조교 <ta@sogang.ac.kr>".into(),
            to: "me@gmail.com".into(),
            cc: "참조 <copy@gmail.com>".into(),
            sent_at: Some("2026-12-13T00:00:00Z".into()),
            body_text: body,
            body_html: Some("<p>html only</p>".into()),
            attachments: Vec::new(),
        },
        too_large: false,
    };
    with_store(app.store_for_test(), |s| {
        let account = s.mail_add_account(
            "gmail",
            "me@gmail.com",
            &[
                folder("INBOX", Role::Inbox),
                folder("[Gmail]/&vPSwuNO4ycDVaA-", Role::Sent),
            ],
        )?;
        let (inbox, sent) = (account.folders[0].id, account.folders[1].id);
        // 2026-12-13T00:00:00Z and an hour and two hours later.
        let mut with_file = message(
            2,
            1_797_123_600,
            "과제 제출",
            "x".repeat(MAX_MAIL_BODY + 10),
            &[],
        );
        with_file.parsed.attachments = vec![Attachment {
            name: "과제.pdf".into(),
            mime: "application/pdf".into(),
            size: 9,
        }];
        s.mail_insert_messages(
            inbox,
            &[
                message(
                    1,
                    1_797_120_000,
                    "수업 안내",
                    "월요일 수업은 휴강입니다.".into(),
                    &["\\Seen"],
                ),
                with_file,
            ],
        )?;
        let mut big = message(3, 1_797_127_200, "큰 메일", String::new(), &[]);
        big.too_large = true;
        big.parsed.body_html = None;
        s.mail_insert_messages(sent, &[big])?;
        let ids: Vec<i64> = s
            .mail_recent(10)?
            .into_iter()
            .rev()
            .map(|recent| recent.item.id)
            .collect();
        Ok([ids[0], ids[1], ids[2]])
    })
    .unwrap()
}

#[tokio::test]
async fn mail_is_listed_and_read_as_plain_text_while_email_is_on() {
    let fixture = Fixture::new(&[CLI]).await;
    let refused = json!({
        "schema": 1,
        "error": {"code": "extension_off", "message": "메일 확장 기능이 꺼져 있습니다."},
    });
    assert_eq!(
        fixture.ask(Command::Mails { limit: None }).await,
        (1, refused.clone())
    );
    assert_eq!(fixture.ask(Command::Mail { id: 1 }).await, (1, refused));
    fixture
        .app
        .settings()
        .set_extension(EMAIL, true)
        .await
        .unwrap();
    let [first, second, third] = seed_mail(&fixture.app);
    let item = |id, folder: &str, role: &str, subject: &str, received: &str, seen, large, files| {
        json!({
            "id": id,
            "account": "me@gmail.com",
            "folder": {"name": folder, "role": role},
            "subject": subject,
            "from": "조교 <ta@sogang.ac.kr>",
            "sent_at": "2026-12-13T00:00:00Z",
            "received_at": received,
            "seen": seen,
            "too_large": large,
            "has_attachments": files,
        })
    };
    let big = item(
        third,
        "[Gmail]/보낸편지함",
        "sent",
        "큰 메일",
        "2026-12-13T02:00:00Z",
        false,
        true,
        false,
    );
    let file = item(
        second,
        "INBOX",
        "inbox",
        "과제 제출",
        "2026-12-13T01:00:00Z",
        false,
        false,
        true,
    );
    let read = item(
        first,
        "INBOX",
        "inbox",
        "수업 안내",
        "2026-12-13T00:00:00Z",
        true,
        false,
        false,
    );
    let account = json!({
        "address": "me@gmail.com",
        "service": "gmail",
        "synced_at": null,
        "last_error": null,
    });
    assert_eq!(
        fixture.ask(Command::Mails { limit: None }).await,
        (
            0,
            json!({
                "schema": 1,
                "generated_at": "2026-12-14T09:00:00+09:00",
                "freshness": {"feed_synced_at": null, "cybercampus_synced_at": null},
                "data": {
                    "accounts": [account.clone()],
                    "items": [big.clone(), file.clone(), read.clone()],
                    "more": false,
                },
            })
        )
    );
    assert_eq!(
        fixture.data(Command::Mails { limit: Some(1) }).await,
        json!({"accounts": [account], "items": [big], "more": true})
    );
    // Plain text only, cut to the bound; never the sanitized HTML.
    let reply = fixture.data(Command::Mail { id: second }).await;
    assert_eq!(
        reply,
        json!({
            "message": file,
            "to": "me@gmail.com",
            "cc": "참조 <copy@gmail.com>",
            "body": "x".repeat(MAX_MAIL_BODY),
            "body_truncated": true,
            "attachments": [{"name": "과제.pdf", "mime": "application/pdf", "size": 9}],
        })
    );
    assert!(!reply.to_string().contains("html only"));
    assert_eq!(
        fixture.data(Command::Mail { id: first }).await,
        json!({
            "message": read,
            "to": "me@gmail.com",
            "cc": "참조 <copy@gmail.com>",
            "body": "월요일 수업은 휴강입니다.",
            "body_truncated": false,
            "attachments": [],
        })
    );
    assert_eq!(
        fixture.ask(Command::Mail { id: 9_999 }).await,
        (
            1,
            json!({"schema": 1, "error": {"code": "not_found", "message": "메일을 찾을 수 없습니다."}})
        )
    );
    // Reading changed nothing: the read state is as it was.
    let items = fixture.app.mail().recent(10).await.unwrap().0;
    assert_eq!(
        items.iter().map(|r| r.item.seen).collect::<Vec<_>>(),
        [false, false, true]
    );
}
