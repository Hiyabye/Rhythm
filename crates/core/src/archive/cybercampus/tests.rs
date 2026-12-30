use super::client::{self, Method, Response};
use super::credentials::Credentials;
use super::*;
use crate::archive::model::{ArchiveQuery, SourceStatus, SyncMode};
use crate::storage::Store;
use std::sync::Arc;

use super::fake::*;

struct Setup {
    _directory: tempfile::TempDir,
    root: std::path::PathBuf,
    store: SharedStore,
    connector: Connector,
    fake: Fake,
}
fn setup(password: Option<&str>) -> Setup {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().to_path_buf();
    let store = Store::open(&root.join("rhythm.sqlite3")).unwrap();
    store.catalog(&crate::archive::definitions()).unwrap();
    store.set_enabled("sogang_notices", true).unwrap();
    store.subscribe(SOURCE_ID, true).unwrap();
    let connector = Connector::memory();
    if let Some(password) = password {
        connector
            .vault
            .save(&Credentials::new("20990001", password).unwrap())
            .unwrap();
    }
    Setup {
        _directory: directory,
        root,
        store: Arc::new(std::sync::Mutex::new(store)),
        connector,
        fake: Fake::default(),
    }
}
async fn run(setup: &Setup) -> Result<(), String> {
    let mut current = with_store(&setup.store, |s| s.source(SOURCE_ID)).unwrap();
    let bytes = AtomicU64::new(0);
    sync(
        &setup.connector,
        &setup.fake,
        &setup.store,
        &setup.root,
        &AtomicBool::new(false),
        &mut current,
        Progress { report: &|_| {} },
        &bytes,
    )
    .await
}

#[tokio::test]
async fn sync_archives_course_notices_files_and_deadlines() {
    let setup = setup(Some("right"));
    run(&setup).await.unwrap();

    let store = setup.store.lock().unwrap();
    let page = store
        .archive_query(&ArchiveQuery {
            source_id: Some(SOURCE_ID.into()),
            ..ArchiveQuery::default()
        })
        .unwrap();
    assert_eq!(page.total, 2);
    let first = page
        .items
        .iter()
        .find(|item| item.title == "[중요] 중간고사 범위 안내")
        .unwrap();
    assert_eq!(first.category.as_deref(), Some("자료구조실습"));
    assert_eq!(first.author.as_deref(), Some("김조교"));
    assert_eq!(first.published_at, "2026-10-23");
    // The first sync is the history of the course, not a burst of new notices.
    assert!(first.historical);
    let detail = store.document(first.id, None).unwrap();
    assert!(detail.body_text.contains("1주차부터 7주차"));
    assert!(!detail.body_html.contains("script") && !detail.body_html.contains("alert"));
    let status = |url: &str| {
        detail
            .resources
            .iter()
            .find(|r| r.url.contains(url))
            .map(|r| r.status.clone())
            .unwrap()
    };
    assert_eq!(
        status("efile_download.acl?FILE_SEQ=SYNFILE01"),
        "downloaded"
    );
    assert_eq!(
        status("/ilosfiles/editor-file/0000/2026/SYNIMG01.png"),
        "downloaded"
    );
    // Images on other hosts are kept as references and never fetched; the
    // attachment list only yields eClass's own download route.
    assert_eq!(status("https://example.org/remote.png"), "unsupported");
    assert!(!detail.resources.iter().any(|r| r.url.contains("elsewhere")));
    let older = page
        .items
        .iter()
        .find(|i| i.title == "첫 수업 안내")
        .unwrap();
    assert_eq!(older.published_at, "2026-09-01");

    let courses = store.cybercampus_courses().unwrap();
    assert_eq!(
        courses.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(),
        ["자료구조실습", "확률과통계"]
    );
    let tasks = store.cybercampus_tasks().unwrap();
    let task = |id: &str| tasks.iter().find(|t| t.item_id == id).unwrap();
    let submitted = task("7000010");
    assert_eq!(submitted.course_name, "자료구조실습");
    assert_eq!(submitted.week, Some(1));
    assert_eq!(submitted.due_at.as_deref(), Some("2026-09-15T23:59"));
    assert_eq!(submitted.late_due_at.as_deref(), Some("2026-09-17T23:59"));
    assert_eq!(submitted.status.as_deref(), Some("정상제출"));
    assert_eq!(submitted.submitted_at.as_deref(), Some("2026-09-14T16:05"));
    assert!(!submitted.pending);
    let open = task("7000020");
    assert_eq!(open.due_at.as_deref(), Some("2026-11-09T23:59"));
    assert_eq!(open.status.as_deref(), Some("미제출"));
    assert_eq!(open.late_due_at, None);
    assert!(open.pending);
    // A TODO item of another kind; its weekday puts January in the next year.
    let quiz = task("6000001");
    assert_eq!(
        (quiz.course_name.as_str(), quiz.label.as_str()),
        ("확률과통계", "퀴즈")
    );
    assert_eq!(quiz.due_at.as_deref(), Some("2027-01-05T10:00"));
    assert!(quiz.pending);
    // Items of courses outside the synced term are ignored.
    assert_eq!(tasks.len(), 3);
    drop(store);

    // The password goes only to the login route, and every request carried
    // only the session cookie of this origin.
    for request in setup.fake.requests() {
        let has_password = request.form.iter().any(|(name, _)| name == "usr_pwd");
        assert_eq!(
            has_password,
            request.path == "/ilos/lo/login.acl",
            "{request:?}"
        );
        assert!(client::validate(
            &Url::parse(&format!(
                "{}{}{}",
                parser::ORIGIN,
                request.path,
                request.query.map(|q| format!("?{q}")).unwrap_or_default()
            ))
            .unwrap()
        )
        .is_ok());
    }
    assert_eq!(setup.fake.logins.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn ta_courses_are_off_by_default_and_fetch_nothing() {
    let setup = setup(Some("right"));
    assert!(!with_store(&setup.store, |s| s.cybercampus_ta()).unwrap());
    run(&setup).await.unwrap();
    let requests = setup.fake.requests();
    assert!(!requests.iter().any(|request| {
        request.path == "/ilos/main/main_form.acl"
            || request.path.starts_with("/ilos/cls/pf/")
            || request.path == "/ilos/cls/st/co/eclass_assist_room.acl"
    }));
    let store = setup.store.lock().unwrap();
    let courses = store.cybercampus_courses().unwrap();
    assert_eq!(courses.len(), 2);
    assert!(courses.iter().all(|course| !course.assistant));
}

#[tokio::test]
async fn ta_courses_sync_notices_only_through_pf_routes_and_hide_when_off() {
    let setup = setup(Some("right"));
    // First seed the student courses; the source is already historical.
    run(&setup).await.unwrap();
    assert!(with_store(&setup.store, |s| s.seed_complete(SOURCE_ID)).unwrap());
    with_store(&setup.store, |s| s.set_cybercampus_ta(true)).unwrap();
    setup.fake.clear();
    run(&setup).await.unwrap();

    let requests = setup.fake.requests();
    assert_eq!(setup.fake.count("/ilos/main/main_form.acl"), 1);
    assert!(requests.iter().any(|request| {
        request.path == "/ilos/cls/st/co/eclass_assist_room.acl"
            && field(&request.form, "KJKEY") == TA_COURSE
            && field(&request.form, "returnURI") == "/ilos/cls/pf/submain/submain_form.acl"
    }));
    assert!(requests.iter().any(|request| {
        request.path == "/ilos/cls/pf/notice/notice_view_pop.acl"
            && field(&request.form, "ARTL_NUM") == TA_NOTICE
    }));
    let list = requests
        .iter()
        .find(|request| request.path == "/ilos/cls/pf/notice/notice_list.acl")
        .unwrap();
    assert_eq!(field(&list.form, "display"), "8");
    assert_eq!(field(&list.form, "start"), "1");
    assert_eq!(setup.fake.count("/ilos/cls/pf/co/efile_list.acl"), 1);
    // The TODO list covers only the courses being taken, not the TA room.
    let todo = requests
        .iter()
        .find(|request| request.path == "/ilos/mp/todo_list.acl")
        .unwrap();
    assert!(!field(&todo.form, "todoKjList").contains(TA_COURSE));
    // No assignment or activity request ran after entering the TA room.
    let ta_entry = requests
        .iter()
        .position(|request| request.path == "/ilos/cls/st/co/eclass_assist_room.acl")
        .unwrap();
    assert!(!requests[ta_entry..].iter().any(|request| {
        request.path == "/ilos/cls/st/activity/activity_list.acl"
            || request.path == "/ilos/cls/st/report/report_view_form.acl"
    }));

    {
        let store = setup.store.lock().unwrap();
        let courses = store.cybercampus_courses().unwrap();
        let assistant: Vec<_> = courses.iter().filter(|course| course.assistant).collect();
        assert_eq!(
            assistant
                .iter()
                .map(|course| course.name.as_str())
                .collect::<Vec<_>>(),
            ["알고리즘"]
        );
        assert_eq!(
            courses
                .iter()
                .filter(|course| !course.assistant)
                .map(|course| course.name.as_str())
                .collect::<Vec<_>>(),
            ["자료구조실습", "확률과통계"]
        );
        // TA notices are ordinary archived notices under the course name, and
        // the first TA sync archives them as history even after the student seed.
        let page = store
            .archive_query(&ArchiveQuery {
                source_id: Some(SOURCE_ID.into()),
                ..ArchiveQuery::default()
            })
            .unwrap();
        let notice = page
            .items
            .iter()
            .find(|item| item.title == "[조교 공지] 실습 일정 안내")
            .unwrap();
        assert_eq!(notice.category.as_deref(), Some("알고리즘"));
        assert!(notice.historical);
        assert_eq!(
            setup.fake.count("/ilos/cls/pf/notice/notice_view_pop.acl"),
            1
        );
        let detail = store.document(notice.id, None).unwrap();
        assert!(detail.body_text.contains("10월 27일"));
        assert!(detail
            .resources
            .iter()
            .any(|resource| resource.url.contains("FILE_SEQ=SYNFILE02")
                && resource.status == "downloaded"));
        // No TA-room assignments or deadlines enter 과제·마감.
        assert!(!store
            .cybercampus_tasks()
            .unwrap()
            .iter()
            .any(|task| task.course_name == "알고리즘"));
    }

    // Switching off hides the TA course and stops asking for it on later
    // syncs; its archived notice stays and remains searchable.
    with_store(&setup.store, |s| s.set_cybercampus_ta(false)).unwrap();
    {
        let store = setup.store.lock().unwrap();
        assert!(store
            .cybercampus_courses()
            .unwrap()
            .iter()
            .all(|course| !course.assistant));
        let page = store
            .archive_query(&ArchiveQuery {
                source_id: Some(SOURCE_ID.into()),
                ..ArchiveQuery::default()
            })
            .unwrap();
        assert!(page
            .items
            .iter()
            .any(|item| item.title == "[조교 공지] 실습 일정 안내"));
    }
    setup.fake.clear();
    run(&setup).await.unwrap();
    let requests = setup.fake.requests();
    assert!(!requests.iter().any(|request| {
        request.path == "/ilos/main/main_form.acl"
            || request.path.starts_with("/ilos/cls/pf/")
            || request.path == "/ilos/cls/st/co/eclass_assist_room.acl"
    }));

    // Switching on again reads the TA room but does not view its unchanged
    // notice again.
    with_store(&setup.store, |s| s.set_cybercampus_ta(true)).unwrap();
    setup.fake.clear();
    run(&setup).await.unwrap();
    assert_eq!(setup.fake.count("/ilos/main/main_form.acl"), 1);
    assert_eq!(
        setup.fake.count("/ilos/cls/pf/notice/notice_view_pop.acl"),
        0
    );
    assert_eq!(setup.fake.count("/ilos/co/efile_download.acl"), 0);
}

#[tokio::test]
async fn a_failed_ta_list_keeps_the_stored_ta_course_and_reports_the_failure() {
    let setup = setup(Some("right"));
    with_store(&setup.store, |s| s.set_cybercampus_ta(true)).unwrap();
    run(&setup).await.unwrap();
    setup.fake.clear();
    setup
        .fake
        .failing
        .lock()
        .unwrap()
        .push("/ilos/main/main_form.acl");
    let error = run(&setup).await.unwrap_err();
    assert!(error.contains("조교 강좌"), "{error}");
    let store = setup.store.lock().unwrap();
    assert!(store
        .cybercampus_courses()
        .unwrap()
        .iter()
        .any(|course| course.assistant && course.name == "알고리즘"));
    // The other courses still refreshed (a failed TA list is not fatal).
    assert!(setup.fake.count("/ilos/cls/st/co/eclass_room2.acl") > 0);
}

/// Winter registration opens while 2학기 still runs: eClass lists 2026^4 first
/// and it already has a course, but the 2학기 courses must stay.
#[tokio::test]
async fn a_seasonal_term_keeps_the_regular_term_before_it() {
    let setup = setup(Some("right"));
    *setup.fake.terms.lock().unwrap() = Some(
        r#"<script>YearInfo[0] = "2026^4"; YearInfo[1] = "2026^3"; YearInfo[2] = "2026^2";</script>"#
            .into(),
    );
    setup.fake.term_courses.lock().unwrap().insert(
        "2026^4".into(),
        r#"<a onclick="eclassRoom('A202641077770101'); return false;" title="미적분학II 강의실 들어가기">강의실</a>"#
            .into(),
    );
    run(&setup).await.unwrap();

    let store = setup.store.lock().unwrap();
    let courses = store.cybercampus_courses().unwrap();
    assert_eq!(
        courses
            .iter()
            .map(|c| (c.name.as_str(), c.year, c.term.as_str()))
            .collect::<Vec<_>>(),
        [
            ("미적분학II", 2026, "4"),
            ("자료구조실습", 2026, "3"),
            ("확률과통계", 2026, "3"),
        ]
    );
    // The 2학기 deadlines are still synced.
    assert_eq!(store.cybercampus_tasks().unwrap().len(), 3);
    drop(store);
    // The summer term is never asked for.
    assert!(!setup
        .fake
        .requests()
        .iter()
        .any(|r| r.path == "/ilos/main/rg/regular_register_list.acl"
            && field(&r.form, "TERM") == "2"));
}

#[tokio::test]
async fn unchanged_notices_and_closed_assignments_are_not_fetched_again() {
    let setup = setup(Some("right"));
    run(&setup).await.unwrap();
    setup.fake.clear();
    run(&setup).await.unwrap();
    assert_eq!(
        setup.fake.count("/ilos/cls/st/notice/notice_view_pop.acl"),
        0
    );
    assert_eq!(setup.fake.count("/ilos/co/efile_download.acl"), 0);
    // Only the open assignment's page is read again.
    let details: Vec<_> = setup
        .fake
        .requests()
        .into_iter()
        .filter(|r| r.path == "/ilos/cls/st/report/report_view_form.acl")
        .map(|r| r.query.unwrap())
        .collect();
    assert_eq!(details, ["RT_SEQ=7000020"]);
    // The session is reused across syncs.
    assert_eq!(setup.fake.logins.load(Ordering::SeqCst), 1);
    {
        let store = setup.store.lock().unwrap();
        assert_eq!(store.cybercampus_tasks().unwrap().len(), 3);
        // The second sync announces nothing as new: it found nothing new.
        assert!(store.seed_complete(SOURCE_ID).unwrap());
    }

    // An edited preview refetches that notice, and only that one.
    *setup.fake.notice_list.lock().unwrap() =
        Some(fixture("notice_list.html").replace("첫 수업은 온라인으로", "첫 수업은 대면으로"));
    setup.fake.clear();
    run(&setup).await.unwrap();
    let views: Vec<_> = setup
        .fake
        .requests()
        .into_iter()
        .filter(|r| r.path == "/ilos/cls/st/notice/notice_view_pop.acl")
        .map(|r| field(&r.form, "ARTL_NUM").to_owned())
        .collect();
    assert_eq!(views, ["9000001"]);
}

#[tokio::test]
async fn an_expired_session_logs_in_again_once() {
    let setup = setup(Some("right"));
    *setup.fake.expire_after.lock().unwrap() = Some(4);
    run(&setup).await.unwrap();
    assert_eq!(setup.fake.logins.load(Ordering::SeqCst), 2);
    let store = setup.store.lock().unwrap();
    assert_eq!(store.cybercampus_tasks().unwrap().len(), 3);
}

#[tokio::test]
async fn a_notice_that_mentions_logging_in_is_not_an_expired_session() {
    let setup = setup(Some("right"));
    *setup.fake.first_view.lock().unwrap() = Some(
        r#"<div class="view_title"><span class="font_headline2">접속 안내</span></div>
<table><tr><th scope="row">작성자</th><td>김교수</td></tr><tr><th scope="row">게시일</th><td>9월 1일 (화) 09:00</td></tr>
<tr><td colspan="2"><div class="editor_content"><p>로그인이 필요합니다. login_form 과 member/login 주소를 확인하세요.</p></div></td></tr></table>"#
            .into(),
    );
    run(&setup).await.unwrap();
    assert_eq!(setup.fake.logins.load(Ordering::SeqCst), 1);
    let store = setup.store.lock().unwrap();
    let page = store
        .archive_query(&ArchiveQuery {
            source_id: Some(SOURCE_ID.into()),
            ..ArchiveQuery::default()
        })
        .unwrap();
    assert_eq!(page.total, 2);
}

#[test]
fn expiry_needs_a_redirect_an_empty_page_or_the_login_form() {
    let html = |body: &str| Response {
        status: 200,
        mime: Some("text/html".into()),
        bytes: body.as_bytes().to_vec(),
        ..Response::default()
    };
    let url = |path: &str| Url::parse(&format!("{}{path}", parser::ORIGIN)).unwrap();
    let notice = url("/ilos/cls/st/notice/notice_view_pop.acl");
    assert!(client::expired(&url("/ilos/index.acl"), &html("<p>x</p>")));
    assert!(client::expired(&notice, &html("  ")));
    assert!(client::expired(
        &notice,
        &html(r#"<form action="/ilos/lo/login.acl"><input type="password" name="usr_pwd"></form>"#)
    ));
    // A page that only sends the browser to the login form: a script, or a
    // few words.
    let filler = "가".repeat(1024);
    assert!(client::expired(
        &notice,
        &html(&format!(
            "<p>{filler}</p><script>alert('로그인이 필요합니다.'); location.href='/ilos/main/member/login_form.acl';</script>"
        ))
    ));
    assert!(client::expired(
        &notice,
        &html("<p>로그인이 필요합니다.</p>")
    ));
    // The same wording as the text of a full notice page is not an expiry.
    assert!(!client::expired(
        &notice,
        &html(&format!(
            "<p>{filler}</p><p>로그인이 필요합니다 login_form member/login usr_pwd</p>"
        ))
    ));
}

fn stopped(setup: &Setup) -> bool {
    Status::read(&setup.connector, &setup.store)
        .unwrap()
        .rejected
}
fn credentials(password: &str) -> Credentials {
    Credentials::new("20990001", password).unwrap()
}
/// A new connector (a relaunch) on the same store, with the login saved.
fn relaunch(setup: &mut Setup, password: &str) {
    setup.connector = Connector::memory();
    setup.connector.vault.save(&credentials(password)).unwrap();
}
const MAINTENANCE: &str = "<p>잠시 점검 중입니다.</p>";

#[tokio::test]
async fn a_rejected_login_is_not_retried_automatically() {
    let mut setup = setup(Some("wrong"));
    with_store(&setup.store, |s| s.set_enabled("cybercampus", true)).unwrap();
    assert_eq!(run(&setup).await.unwrap_err(), client::REJECTED);
    assert!(stopped(&setup));
    setup.fake.clear();
    assert_eq!(run(&setup).await.unwrap_err(), client::REJECTED);
    assert!(setup.fake.requests().is_empty());
    assert_eq!(setup.fake.logins.load(Ordering::SeqCst), 1);
    // The rejection survives a relaunch: no password is sent again.
    relaunch(&mut setup, "wrong");
    assert!(stopped(&setup));
    assert_eq!(run(&setup).await.unwrap_err(), client::REJECTED);
    assert!(setup.fake.requests().is_empty());
    // Saving the login again retries and clears the guard.
    let cancel = AtomicBool::new(false);
    setup
        .connector
        .save_login(&setup.fake, &setup.store, &credentials("right"), &cancel)
        .await
        .unwrap();
    assert!(!stopped(&setup));
    run(&setup).await.unwrap();
}

#[tokio::test]
async fn forgetting_the_login_clears_the_guard() {
    let setup = setup(Some("wrong"));
    run(&setup).await.unwrap_err();
    assert!(stopped(&setup));
    setup.connector.forget_login(&setup.store).await.unwrap();
    assert!(!stopped(&setup));
    assert_eq!(
        Status::read(&setup.connector, &setup.store).unwrap().id,
        None
    );
}

#[tokio::test]
async fn three_unrecognised_login_answers_in_a_row_stop_automatic_logins() {
    let mut setup = setup(Some("right"));
    with_store(&setup.store, |s| s.set_enabled("cybercampus", true)).unwrap();
    setup.fake.login_pages.lock().unwrap().extend([
        MAINTENANCE.to_string(),
        MAINTENANCE.into(),
        MAINTENANCE.into(),
    ]);
    // Each answer comes after a relaunch: the count is persisted.
    assert!(run(&setup)
        .await
        .unwrap_err()
        .contains("확인하지 못했습니다"));
    relaunch(&mut setup, "right");
    assert!(run(&setup)
        .await
        .unwrap_err()
        .contains("확인하지 못했습니다"));
    assert!(!stopped(&setup));
    relaunch(&mut setup, "right");
    assert_eq!(run(&setup).await.unwrap_err(), client::REJECTED);
    assert!(stopped(&setup));
    assert_eq!(setup.fake.logins.load(Ordering::SeqCst), 3);
    // No further login POST, also after another relaunch, until the user saves.
    setup.fake.clear();
    relaunch(&mut setup, "right");
    assert_eq!(run(&setup).await.unwrap_err(), client::REJECTED);
    assert_eq!(setup.fake.count("/ilos/lo/login.acl"), 0);
    let cancel = AtomicBool::new(false);
    setup
        .connector
        .save_login(&setup.fake, &setup.store, &credentials("right"), &cancel)
        .await
        .unwrap();
    assert!(!stopped(&setup));
    run(&setup).await.unwrap();
}

#[tokio::test]
async fn a_successful_login_resets_the_unrecognised_count() {
    let setup = setup(Some("right"));
    let cancel = AtomicBool::new(false);
    let right = credentials("right");
    let login = || {
        setup
            .connector
            .session
            .login(&setup.fake, &setup.store, &right, &cancel)
    };
    setup
        .fake
        .login_pages
        .lock()
        .unwrap()
        .extend([MAINTENANCE.to_string(), MAINTENANCE.into()]);
    login().await.unwrap_err();
    login().await.unwrap_err();
    login().await.unwrap();
    // Two more do not stop: the count started over.
    setup
        .fake
        .login_pages
        .lock()
        .unwrap()
        .extend([MAINTENANCE.to_string(), MAINTENANCE.into()]);
    login().await.unwrap_err();
    login().await.unwrap_err();
    assert!(!stopped(&setup));
}

/// The scripted eClass, except that the login POST fails in transport: the
/// session page answers, so each attempt reaches the login request itself.
struct LoginUnreachable<'a>(&'a Fake);
impl client::Http for LoginUnreachable<'_> {
    async fn send(
        &self,
        url: &Url,
        method: &Method,
        cookie: Option<String>,
        limit: usize,
        cancel: &AtomicBool,
    ) -> Result<Response, String> {
        if url.path() == "/ilos/lo/login.acl" {
            self.0.logins.fetch_add(1, Ordering::SeqCst);
            return Err("사이버캠퍼스에 안전하게 연결하지 못했습니다.".into());
        }
        self.0.send(url, method, cookie, limit, cancel).await
    }
}
#[tokio::test]
async fn transport_failures_do_not_count_as_unrecognised_answers() {
    let setup = setup(Some("right"));
    let cancel = AtomicBool::new(false);
    let unreachable = LoginUnreachable(&setup.fake);
    for _ in 0..5 {
        setup
            .connector
            .session
            .login(&unreachable, &setup.store, &credentials("right"), &cancel)
            .await
            .unwrap_err();
    }
    assert_eq!(setup.fake.logins.load(Ordering::SeqCst), 5);
    assert!(!stopped(&setup));
    // Not counted at all: two unrecognised answers afterwards still leave
    // automatic logins on (the third in a row would stop them).
    setup
        .fake
        .login_pages
        .lock()
        .unwrap()
        .extend([MAINTENANCE.to_string(), MAINTENANCE.into()]);
    for _ in 0..2 {
        setup
            .connector
            .session
            .login(&setup.fake, &setup.store, &credentials("right"), &cancel)
            .await
            .unwrap_err();
    }
    assert!(!stopped(&setup));
    run(&setup).await.unwrap();
}

#[tokio::test]
async fn sync_without_a_saved_login_makes_no_request() {
    let setup = setup(None);
    assert_eq!(run(&setup).await.unwrap_err(), client::NO_LOGIN);
    assert!(setup.fake.requests().is_empty());
}

#[test]
fn requests_stay_on_approved_eclass_routes() {
    for allowed in [
        "https://eclass.sogang.ac.kr/ilos/mp/todo_list.acl",
        "https://eclass.sogang.ac.kr/ilos/main/main_form.acl",
        "https://eclass.sogang.ac.kr/ilos/cls/st/co/eclass_assist_room.acl",
        "https://eclass.sogang.ac.kr/ilos/cls/pf/notice/notice_list.acl",
        "https://eclass.sogang.ac.kr/ilos/cls/pf/notice/notice_view_pop.acl",
        "https://eclass.sogang.ac.kr/ilos/cls/pf/co/efile_list.acl",
        "https://eclass.sogang.ac.kr/ilos/co/efile_download.acl?FILE_SEQ=A&CONTENT_SEQ=1",
        "https://eclass.sogang.ac.kr/ilosfiles/editor-file/0000/2026/A.png",
    ] {
        assert!(
            client::validate(&Url::parse(allowed).unwrap()).is_ok(),
            "{allowed}"
        );
    }
    for blocked in [
        "http://eclass.sogang.ac.kr/ilos/mp/todo_list.acl",
        "https://eclass.sogang.ac.kr:8443/ilos/mp/todo_list.acl",
        "https://saint.sogang.ac.kr/ilos/mp/todo_list.acl",
        "https://eclass.sogang.ac.kr/ilos/cls/st/report/report_insert.acl",
        "https://eclass.sogang.ac.kr/ilos/cls/st/report/report_delete.acl",
        "https://eclass.sogang.ac.kr/ilosfiles/editor-file/../../etc/passwd",
        "https://user:pw@eclass.sogang.ac.kr/ilos/mp/todo_list.acl",
    ] {
        assert!(
            client::validate(&Url::parse(blocked).unwrap()).is_err(),
            "{blocked}"
        );
    }
    assert!(client::validate(
        &Url::parse("https://eclass.sogang.ac.kr/ilos/co/efile_download.acl?FILE_SEQ=A").unwrap()
    )
    .is_ok());
    assert!(client::validate(&Url::parse("https://www.sogang.ac.kr/file.pdf").unwrap()).is_err());
}

#[test]
fn credentials_are_validated_and_never_debug_printed() {
    assert!(Credentials::new("", "x").is_err());
    assert!(Credentials::new("2099 0001", "x").is_err());
    assert!(Credentials::new("20990001", "").is_err());
    let credentials = Credentials::new(" 20990001 ", "secret-password").unwrap();
    assert_eq!(credentials.id, "20990001");
    assert!(!format!("{credentials:?}").contains("secret-password"));
}

mod parsing {
    use super::super::parser::*;
    use super::fixture;

    #[test]
    fn terms_and_courses() {
        assert_eq!(
            terms(&fixture("terms.html"))
                .into_iter()
                .map(|t| format!("{}^{}", t.year, t.term))
                .collect::<Vec<_>>(),
            ["2026^3", "2026^1", "2025^3"]
        );
        assert_eq!(
            courses(&fixture("courses.html")),
            [
                Course {
                    key: "A202631099990101".into(),
                    name: "자료구조실습".into()
                },
                Course {
                    key: "A202631088880202".into(),
                    name: "확률과통계".into()
                }
            ]
        );
        assert!(entered(r#"{"isError":false}"#).is_ok());
        assert!(entered(r#"{"isError":true,"message":"권한 없음"}"#)
            .unwrap_err()
            .contains("권한 없음"));
        assert!(entered("<html>").is_err());
    }

    #[test]
    fn assistant_courses_and_pf_notice_pages() {
        assert_eq!(
            assistant_courses(&fixture("main_form.html")),
            [AssistantCourse {
                key: "A202631077770202".into(),
                name: "알고리즘".into(),
                year: 2026,
                term: "3".into(),
            },]
        );
        // Student anchors and malformed TA anchors are not TA courses.
        assert!(assistant_courses(
            r#"<a onclick="eclassRoom('A1');" title="자료구조 강의실 들어가기">강의실</a>
               <a onclick="eclassAssistRoom('A2','1');" title="잘못된 강좌 강의실 들어가기" kj_year="2026" kj_term="3">강의실</a>
               <a onclick="eclassAssistRoom('A3','0');" title="연도 없음 강의실 들어가기" kj_term="3">강의실</a>"#
        )
        .is_empty());
        assert!(assistant_entered(
            "<script>top.location.href='/ilos/cls/pf/submain/submain_form.acl';</script>"
        )
        .is_ok());
        assert!(assistant_entered(r#"{"isError":false}</script>"#).is_ok());
        assert!(
            assistant_entered(r#"{"isError":true,"message":"권한 없음"}"#)
                .unwrap_err()
                .contains("권한 없음")
        );

        let list = notice_list(&fixture("assistant_notice_list.html")).unwrap();
        assert_eq!(list.total, 1);
        assert_eq!(list.rows[0].seq, "9100001");
        assert_eq!(list.rows[0].title, "[조교 공지] 실습 일정 안내");
        let view = notice_view(&fixture("assistant_notice_view.html")).unwrap();
        assert_eq!(view.title, "[조교 공지] 실습 일정 안내");
        assert_eq!(view.posted, "10월 25일 (일) 10:00");
        assert!(view.body_html.contains("10월 27일"));
        assert_eq!(view.files.unwrap().path, "/ilos/cls/pf/co/efile_list.acl");
    }

    #[test]
    fn notice_list_and_view() {
        let list = notice_list(&fixture("notice_list.html")).unwrap();
        assert_eq!(list.total, 2);
        assert_eq!(list.rows[0].seq, "9000002");
        assert_eq!(list.rows[0].title, "[중요] 중간고사 범위 안내");
        assert!(list.rows[1].preview.starts_with("첫 수업은"));
        // A count without rows means the page changed shape, not an empty board.
        assert!(notice_list(r#"<script>.total_num").text('3');</script>"#).is_err());
        assert!(notice_list("<p>no count</p>").is_err());

        let view = notice_view(&fixture("notice_view.html")).unwrap();
        assert_eq!(view.title, "[중요] 중간고사 범위 안내");
        assert_eq!(view.author.as_deref(), Some("김조교"));
        assert_eq!(view.posted, "10월 23일 (금) 23:42");
        // Nested divs stay inside the body (eclass-cli's regex once cut them).
        assert!(view.body_html.contains("7주차"));
        let files = view.files.unwrap();
        assert_eq!(files.path, "/ilos/cls/st/co/efile_list.acl");
        assert_eq!(
            files.fields,
            [
                ("ud", "20990001".to_owned()),
                ("ky", "A202631099990101".to_owned()),
                ("pf_st_flag", "2".to_owned()),
                ("CONTENT_SEQ", "SYNTHETICSEQ01".to_owned())
            ]
        );
        let resources = attachments(&fixture("efile_list.html"));
        assert_eq!(resources.len(), 1);
        assert_eq!(resources[0].filename, "중간고사_범위.pdf");
        assert_eq!(
            resources[0].url,
            "https://eclass.sogang.ac.kr/ilos/co/efile_download.acl?FILE_SEQ=SYNFILE01&CONTENT_SEQ=8000001"
        );
    }

    #[test]
    fn assignments_and_todo() {
        let rows = assignments(&fixture("activity.html")).unwrap();
        assert_eq!(
            rows,
            [
                AssignmentRow {
                    seq: "7000010".into(),
                    title: "실습 과제 1".into(),
                    week: Some(1),
                    open: false
                },
                AssignmentRow {
                    seq: "7000020".into(),
                    title: "실습 과제 2".into(),
                    week: Some(9),
                    open: true
                }
            ]
        );
        let open = assignment(&fixture("report_open.html")).unwrap();
        assert_eq!(open.status.as_deref(), Some("미제출"));
        assert_eq!(open.submitted_at, None);
        assert_eq!(open.late_due_at, None);
        assert!(assignment("<p>not an assignment</p>").is_err());
        // No 마감일 row means no deadline; a page without its info table is broken.
        let undated = assignment(&super::without_deadline("report_open.html")).unwrap();
        assert_eq!(
            (undated.title.as_str(), undated.due_at, undated.opens_at),
            ("실습 과제 2", None, Some("2026-11-02T10:00".into()))
        );
        assert!(assignment(
            r#"<span class="font_headline2">실습 과제 2</span><p class="no_submit">미제출</p>"#
        )
        .is_err());

        // Zero rows are an empty list only on a page with the list's template.
        assert_eq!(assignments(&fixture("activity_empty.html")), Ok(vec![]));
        assert!(assignments("<div>점검 중입니다</div>").is_err());
        // The empty-state element must say so; the class alone is not enough.
        assert!(assignments(r#"<div class="error_message">권한이 없습니다.</div>"#).is_err());
        assert_eq!(todo(&fixture("todo_empty.html")), Ok(vec![]));
        assert!(todo("<div>점검 중입니다</div>").is_err());

        let items = todo(&fixture("todo.html")).unwrap();
        // Items of other courses are parsed; the sync keeps only its own.
        assert_eq!(items.len(), 3);
        assert_eq!(items[2].course_key, "A000000000000000");
        assert_eq!(items[0].title, "실습 과제 2");
        assert_eq!(items[0].label, "과제");
        assert_eq!(items[0].due, "11월 9일 (월) 23:59");
        assert_eq!(items[1].category, "test");
    }

    #[test]
    fn dates_take_the_year_whose_weekday_matches() {
        assert_eq!(
            full_datetime("2026.10.25 (일) 23:59").as_deref(),
            Some("2026-10-25T23:59")
        );
        assert_eq!(full_datetime("2026.02.30 (월) 10:00"), None);
        assert_eq!(full_datetime("무제한"), None);
        assert_eq!(
            month_day("10월 23일 (금) 23:42", 2026).as_deref(),
            Some("2026-10-23T23:42")
        );
        // 2026-01-05 is a Monday, 2027-01-05 a Tuesday.
        assert_eq!(
            month_day("1월 5일 (화) 10:00", 2026).as_deref(),
            Some("2027-01-05T10:00")
        );
        assert_eq!(
            month_day("1월 5일 (월)", 2026).as_deref(),
            Some("2026-01-05")
        );
        // An unmatched weekday falls back to the course year.
        assert_eq!(
            month_day("3월 2일 (일) 09:00", 2026).as_deref(),
            Some("2026-03-02T09:00")
        );
        assert_eq!(month_day("13월 2일", 2026), None);
    }

    #[test]
    fn twelve_hour_times_keep_the_afternoon() {
        // The forms eClass renders when the account's clock is set to 12 hours.
        assert_eq!(
            full_datetime("2026.09.22 (화) 오후 7:06").as_deref(),
            Some("2026-09-22T19:06")
        );
        assert_eq!(
            full_datetime("2026.10.05 (월) 오후 12:59").as_deref(),
            Some("2026-10-05T12:59")
        );
        assert_eq!(
            month_day("11월 22일 (일) 오후 11:59", 2026).as_deref(),
            Some("2026-11-22T23:59")
        );
        assert_eq!(
            full_datetime("2026.11.09 (월) 오후 02:59").as_deref(),
            Some("2026-11-09T14:59")
        );
        assert_eq!(
            full_datetime("2026.11.09 (월) 오전 2:59").as_deref(),
            Some("2026-11-09T02:59")
        );
        assert_eq!(
            month_day("11월 9일 (월) 오후 2:59", 2026).as_deref(),
            Some("2026-11-09T14:59")
        );
        assert_eq!(
            month_day("11월 9일 (월) 02:59 PM", 2026).as_deref(),
            Some("2026-11-09T14:59")
        );
        // Noon and midnight are 12 in the 12-hour clock.
        assert_eq!(
            full_datetime("2026.11.09 (월) 오후 12:00").as_deref(),
            Some("2026-11-09T12:00")
        );
        assert_eq!(
            full_datetime("2026.11.09 (월) 오전 12:30").as_deref(),
            Some("2026-11-09T00:30")
        );
        // A marker with a 24-hour value is contradictory.
        assert_eq!(
            full_datetime("2026.11.09 (월) 오후 14:59").as_deref(),
            Some("2026-11-09")
        );
    }
}

/// The scripted eClass behind the sync controller, calling `hook` before
/// each notice list request.
struct Hooked<'a> {
    fake: Fake,
    hook: Box<dyn Fn() + Send + Sync + 'a>,
}
impl client::Http for Hooked<'_> {
    async fn send(
        &self,
        url: &Url,
        method: &Method,
        cookie: Option<String>,
        limit: usize,
        cancel: &AtomicBool,
    ) -> Result<Response, String> {
        if url.path() == "/ilos/cls/st/notice/notice_list.acl" {
            (self.hook)();
        }
        self.fake.send(url, method, cookie, limit, cancel).await
    }
}
/// A sync controller whose eClass login is saved, with the Cybercampus
/// extension on.
fn controller(setup: &Setup) -> Arc<crate::archive::sync::Controller> {
    with_store(&setup.store, |s| s.set_enabled("cybercampus", true)).unwrap();
    let controller = crate::archive::sync::Controller::with_connector(Connector::memory());
    controller
        .cybercampus
        .vault
        .save(&Credentials::new("20990001", "right").unwrap())
        .unwrap();
    controller
}
fn source_status(setup: &Setup) -> SourceStatus {
    with_store(&setup.store, |s| s.source(SOURCE_ID))
        .unwrap()
        .status
}

#[tokio::test]
async fn the_controller_collects_cybercampus_and_keeps_only_scheduler_outcomes() {
    let setup = setup(None);
    let controller = controller(&setup);
    let start = |lease: Option<crate::operation_gate::AdmissionLease>| {
        let (store, root, http) = (
            setup.store.clone(),
            setup.root.clone(),
            Arc::new(Fake::default()),
        );
        match lease {
            Some(lease) => {
                controller.start_tracked_admitted(store, root, http, None, SyncMode::Refresh, lease)
            }
            None => {
                controller.start_tracked_with_transport(store, root, http, None, SyncMode::Refresh)
            }
        }
        .unwrap()
        .1
    };
    let tracked = start(None);
    controller.wait().await;
    let outcome = controller.take_task_outcome(tracked).unwrap().unwrap();
    assert!(outcome.result.is_ok(), "{outcome:?}");
    assert_eq!(source_status(&setup), SourceStatus::Completed);
    assert_eq!(
        with_store(&setup.store, |s| s.archive_query(&ArchiveQuery::default()))
            .unwrap()
            .total,
        2
    );
    // A command-path job holds a lease and nobody takes its outcome.
    let gate = Arc::new(crate::operation_gate::AdmissionGate::default());
    let untracked = start(Some(gate.shared().await.unwrap()));
    controller.wait().await;
    assert!(controller.take_task_outcome(untracked).is_err());

    // A failed sync is the job's failure.
    controller.cybercampus.vault.clear().unwrap();
    let failed = start(None);
    controller.wait().await;
    let outcome = controller.take_task_outcome(failed).unwrap().unwrap();
    assert!(outcome.result.unwrap_err().contains(client::NO_LOGIN));
    assert!(!outcome.cancelled);
    assert_eq!(source_status(&setup), SourceStatus::Failed);
}

/// An eClass connector with a bug: the first request panics.
struct Panicking;
impl client::Http for Panicking {
    async fn send(
        &self,
        _: &Url,
        _: &Method,
        _: Option<String>,
        _: usize,
        _: &AtomicBool,
    ) -> Result<Response, String> {
        panic!("a connector bug");
    }
}

/// Exit, maintenance and the scheduler wait for the job with `wait`, so a job
/// task that panics must still end the job.
#[tokio::test]
async fn a_job_that_panics_still_ends_so_waiting_for_it_returns() {
    let setup = setup(None);
    let controller = controller(&setup);
    let start = |http| {
        controller
            .start_tracked_with_transport(
                setup.store.clone(),
                setup.root.clone(),
                http,
                None,
                SyncMode::Refresh,
            )
            .unwrap()
            .1
    };
    let task = start(Arc::new(Panicking));
    tokio::time::timeout(std::time::Duration::from_secs(10), controller.wait())
        .await
        .expect("a panicked job must not stay busy");
    let outcome = controller.take_task_outcome(task).unwrap().unwrap();
    assert_eq!(
        outcome.result,
        Err("동기화를 중단했습니다. 저장된 자료는 유지됩니다.".into())
    );
    assert!(!controller.status().unwrap().running);
    // The next job is admitted and runs.
    let next = controller
        .start_tracked_with_transport(
            setup.store.clone(),
            setup.root.clone(),
            Arc::new(Fake::default()),
            None,
            SyncMode::Refresh,
        )
        .unwrap()
        .1;
    controller.wait().await;
    assert!(controller
        .take_task_outcome(next)
        .unwrap()
        .unwrap()
        .result
        .is_ok());
}

#[tokio::test]
async fn admission_takes_only_cybercampus_with_its_extension_on() {
    let setup = setup(Some("right"));
    let controller = crate::archive::sync::Controller::with_connector(Connector::memory());
    let start = |ids: Option<&[&str]>, mode: SyncMode| {
        let started = controller.start_tracked_with_transport(
            setup.store.clone(),
            setup.root.clone(),
            Arc::new(Fake::default()),
            ids.map(|ids| ids.iter().map(|id| id.to_string()).collect()),
            mode,
        );
        started.map(|_| ())
    };
    // The notices extension does not cover the Cybercampus source.
    assert!(start(Some(&[SOURCE_ID]), SyncMode::Refresh).is_err());
    with_store(&setup.store, |s| s.set_enabled("cybercampus", true)).unwrap();
    // Public boards come from the feed, and crawl-only modes are gone.
    with_store(&setup.store, |s| s.subscribe("sogang-academic", true)).unwrap();
    assert!(start(Some(&["sogang-academic"]), SyncMode::Refresh).is_err());
    assert!(start(Some(&[SOURCE_ID, "sogang-academic"]), SyncMode::Refresh).is_err());
    // A file retry is not a job, and old crawl modes no longer parse.
    assert!(start(None, SyncMode::Resource).is_err());
    for retired in ["historical", "resource", ""] {
        assert!(retired.parse::<SyncMode>().is_err(), "{retired}");
    }
    for name in ["refresh", "incremental", "skipped", "resources"] {
        let mode: SyncMode = name.parse().unwrap();
        start(None, mode).unwrap();
        controller.wait().await;
    }
    start(Some(&[SOURCE_ID]), SyncMode::Refresh).unwrap();
    controller.wait().await;
}

#[tokio::test]
async fn unsubscribing_stops_the_sync_and_cancelling_cancels_the_job() {
    for unsubscribe in [true, false] {
        let setup = setup(None);
        let controller = controller(&setup);
        let source = with_store(&setup.store, |s| s.source(SOURCE_ID)).unwrap();
        let http = Hooked {
            fake: Fake::default(),
            hook: Box::new(|| {
                if unsubscribe {
                    with_store(&setup.store, |s| s.subscribe(SOURCE_ID, false)).unwrap();
                    controller.cancel_source(SOURCE_ID);
                } else {
                    controller.cancel();
                }
            }),
        };
        let outcome = controller
            .execute(&setup.store, &setup.root, &http, source, SyncMode::Refresh)
            .await;
        assert_eq!(outcome.is_ok(), unsubscribe, "{outcome:?}");
        if let Err(error) = outcome {
            assert_eq!(error, "동기화를 중단했습니다. 저장된 자료는 유지됩니다.");
        }
        assert_eq!(source_status(&setup), SourceStatus::Cancelled);
        assert_eq!(http.fake.count("/ilos/cls/st/notice/notice_list.acl"), 1);
    }
}

#[tokio::test]
async fn retrying_a_third_party_image_of_a_notice_stays_with_the_connector() {
    let setup = setup(Some("right"));
    run(&setup).await.unwrap();
    // Only the Cybercampus extension is on, as when the notices switch is off.
    with_store(&setup.store, |s| s.set_enabled("sogang_notices", false)).unwrap();
    let controller = controller(&setup);
    let (image, file) = with_store(&setup.store, |s| {
        let id = s
            .archive_query(&ArchiveQuery {
                source_id: Some(SOURCE_ID.into()),
                ..ArchiveQuery::default()
            })?
            .items
            .iter()
            .find(|i| i.title == "[중요] 중간고사 범위 안내")
            .unwrap()
            .id;
        let resources = s.document(id, None)?.resources;
        let find = |url: &str| resources.iter().find(|r| r.url.contains(url)).unwrap().id;
        Ok((
            find("https://example.org/remote.png"),
            find("efile_download.acl?FILE_SEQ=SYNFILE01"),
        ))
    })
    .unwrap();
    let gate = Arc::new(crate::operation_gate::AdmissionGate::default());
    let status = |id: i64| with_store(&setup.store, |s| s.resource(id)).unwrap().status;

    // The image on another host: owned by the connector, no request at all.
    let http = Arc::new(Fake::default());
    controller
        .retry_admitted(
            setup.store.clone(),
            setup.root.clone(),
            crate::archive::network::Client::new("Rhythm/test").unwrap(),
            http.clone(),
            image,
            gate.shared().await.unwrap(),
        )
        .unwrap();
    assert_eq!(controller.owner(), "cybercampus");
    controller.wait().await;
    assert!(http.requests().is_empty(), "{:?}", http.requests());
    assert_eq!(status(image), "unsupported");

    // An eClass file still downloads again through the session.
    let http = Arc::new(Fake::default());
    controller
        .retry_admitted(
            setup.store.clone(),
            setup.root.clone(),
            crate::archive::network::Client::new("Rhythm/test").unwrap(),
            http.clone(),
            file,
            gate.shared().await.unwrap(),
        )
        .unwrap();
    controller.wait().await;
    assert!(http.count("/ilos/co/efile_download.acl") >= 1);
    assert_eq!(status(file), "downloaded");
}

/// The scripted eClass, calling `hook` when the login POST arrives.
struct OnLogin<'a> {
    fake: Fake,
    hook: Box<dyn Fn() + Send + Sync + 'a>,
}
impl client::Http for OnLogin<'_> {
    async fn send(
        &self,
        url: &Url,
        method: &Method,
        cookie: Option<String>,
        limit: usize,
        cancel: &AtomicBool,
    ) -> Result<Response, String> {
        if url.path() == "/ilos/lo/login.acl" {
            (self.hook)();
        }
        self.fake.send(url, method, cookie, limit, cancel).await
    }
}
fn setup_enabled() -> Setup {
    let setup = setup(None);
    with_store(&setup.store, |s| s.set_enabled("cybercampus", true)).unwrap();
    setup
}

#[tokio::test]
async fn a_save_does_not_store_the_login_after_a_forget_or_a_disable_meanwhile() {
    let cancel = AtomicBool::new(false);
    let right = credentials("right");

    // Nothing intervenes: the login is stored.
    let setup = setup_enabled();
    setup
        .connector
        .save_login(&setup.fake, &setup.store, &right, &cancel)
        .await
        .unwrap();
    assert!(setup.connector.vault.load().unwrap().is_some());

    // The user forgets the login while the save waits for eClass.
    let setup = setup_enabled();
    let http = OnLogin {
        fake: Fake::default(),
        hook: Box::new(|| setup.connector.forget_stored().unwrap()),
    };
    let error = setup
        .connector
        .save_login(&http, &setup.store, &right, &cancel)
        .await
        .unwrap_err();
    assert!(error.contains("삭제"), "{error}");
    assert!(setup.connector.vault.load().unwrap().is_none());

    // The extension is turned off while the save waits.
    let setup = setup_enabled();
    let http = OnLogin {
        fake: Fake::default(),
        hook: Box::new(|| {
            with_store(&setup.store, |s| s.set_enabled("cybercampus", false)).unwrap();
        }),
    };
    let error = setup
        .connector
        .save_login(&http, &setup.store, &right, &cancel)
        .await
        .unwrap_err();
    assert!(error.contains("확장 기능"), "{error}");
    assert!(setup.connector.vault.load().unwrap().is_none());
}

/// #742 D6: saving a login subscribes 강의 공지 again; a refused login does
/// not change the subscription.
#[tokio::test]
async fn a_saved_login_subscribes_the_cybercampus_board() {
    let setup = setup_enabled();
    with_store(&setup.store, |s| s.subscribe(SOURCE_ID, false)).unwrap();
    let cancel = AtomicBool::new(false);
    setup
        .connector
        .save_login(&setup.fake, &setup.store, &credentials("wrong"), &cancel)
        .await
        .unwrap_err();
    assert!(
        !with_store(&setup.store, |s| s.source(SOURCE_ID))
            .unwrap()
            .subscribed
    );
    setup
        .connector
        .save_login(&setup.fake, &setup.store, &credentials("right"), &cancel)
        .await
        .unwrap();
    let source = with_store(&setup.store, |s| s.source(SOURCE_ID)).unwrap();
    assert!(source.subscribed);
    assert!(source.selected);
}

const VIEW: &str = "/ilos/cls/st/notice/notice_view_pop.acl";
fn views_of(setup: &Setup, seq: &str) -> usize {
    setup
        .fake
        .requests()
        .iter()
        .filter(|r| r.path == VIEW && field(&r.form, "ARTL_NUM") == seq)
        .count()
}
fn task_titles(setup: &Setup) -> Vec<String> {
    let mut titles = setup
        .store
        .lock()
        .unwrap()
        .cybercampus_tasks()
        .unwrap()
        .into_iter()
        .map(|t| format!("{}{}", t.item_id, if t.pending { "*" } else { "" }))
        .collect::<Vec<_>>();
    titles.sort();
    titles
}

/// An assignment fixture page without its 마감일 row.
fn without_deadline(name: &str) -> String {
    let page = fixture(name);
    let heading = page.find("<th scope=\"row\">마감일</th>").unwrap();
    let start = page[..heading].rfind("<tr>").unwrap();
    let end = heading + page[heading..].find("</tr>").unwrap() + "</tr>".len();
    format!("{}{}", &page[..start], &page[end..])
}

#[tokio::test]
async fn an_assignment_without_a_deadline_keeps_its_course_syncing() {
    let setup = setup(Some("right"));
    setup.fake.reports.lock().unwrap().insert(
        "RT_SEQ=7000020".into(),
        without_deadline("report_open.html"),
    );
    run(&setup).await.unwrap();
    assert_eq!(task_titles(&setup), ["6000001*", "7000010", "7000020*"]);
    let tasks = setup.store.lock().unwrap().cybercampus_tasks().unwrap();
    let open = tasks.iter().find(|t| t.item_id == "7000020").unwrap();
    assert_eq!(open.due_at, None);
    assert_eq!(open.status.as_deref(), Some("미제출"));
}

#[tokio::test]
async fn a_closed_assignment_read_from_its_page_is_read_once() {
    // Without a 마감일 row, and without any submit status on the page.
    let pages = [
        (
            without_deadline("report_submitted.html"),
            None,
            Some("정상제출"),
        ),
        (
            fixture("report_submitted.html").replace("submit_info_box", "other_box"),
            Some("2026-09-15T23:59"),
            None,
        ),
    ];
    for (page, due_at, status) in pages {
        closed_assignment_is_read_once(page, due_at, status).await;
    }
}

async fn closed_assignment_is_read_once(page: String, due_at: Option<&str>, status: Option<&str>) {
    let setup = setup(Some("right"));
    setup
        .fake
        .reports
        .lock()
        .unwrap()
        .insert("RT_SEQ=7000010".into(), page);
    let closed_reads = |setup: &Setup| {
        setup
            .fake
            .requests()
            .iter()
            .filter(|r| {
                r.path == "/ilos/cls/st/report/report_view_form.acl"
                    && r.query.as_deref() == Some("RT_SEQ=7000010")
            })
            .count()
    };
    run(&setup).await.unwrap();
    assert_eq!(closed_reads(&setup), 1);
    {
        let tasks = setup.store.lock().unwrap().cybercampus_tasks().unwrap();
        let closed = tasks.iter().find(|t| t.item_id == "7000010").unwrap();
        assert_eq!(closed.due_at.as_deref(), due_at);
        assert_eq!(closed.status.as_deref(), status);
    }
    setup.fake.clear();
    run(&setup).await.unwrap();
    assert_eq!(
        closed_reads(&setup),
        0,
        "stored from its page: not read again"
    );
}

#[tokio::test]
async fn a_notice_that_never_parses_blocks_neither_deadlines_nor_the_seed_nor_a_second_view() {
    let setup = setup(Some("right"));
    *setup.fake.first_view.lock().unwrap() =
        Some(FIRST_VIEW.replace("9월 1일 (화) 09:00", "날짜 없음"));
    run(&setup).await.unwrap();
    {
        let store = setup.store.lock().unwrap();
        // The good notice is archived, the bad one only recorded as skipped.
        let page = store
            .archive_query(&ArchiveQuery {
                source_id: Some(SOURCE_ID.into()),
                ..ArchiveQuery::default()
            })
            .unwrap();
        assert_eq!(page.total, 1);
        assert_eq!(store.source(SOURCE_ID).unwrap().skipped_count, 1);
        assert!(store.seed_complete(SOURCE_ID).unwrap());
    }
    assert_eq!(
        task_titles(&setup),
        ["6000001*", "7000010", "7000020*"],
        "assignments of the course were still replaced"
    );
    assert_eq!(views_of(&setup, "9000001"), 1);

    setup.fake.clear();
    run(&setup).await.unwrap();
    assert_eq!(
        views_of(&setup, "9000001"),
        0,
        "unchanged: not viewed again"
    );

    // An edited row is looked at again.
    *setup.fake.notice_list.lock().unwrap() =
        Some(fixture("notice_list.html").replace("첫 수업은 온라인으로", "첫 수업은 대면으로"));
    setup.fake.clear();
    run(&setup).await.unwrap();
    assert_eq!(views_of(&setup, "9000001"), 1);
}

#[tokio::test]
async fn an_archived_notice_whose_edit_never_parses_is_not_viewed_on_every_sync() {
    let setup = setup(Some("right"));
    run(&setup).await.unwrap();
    assert_eq!(views_of(&setup, "9000001"), 1);

    // The row changes and the edited page no longer parses.
    *setup.fake.notice_list.lock().unwrap() =
        Some(fixture("notice_list.html").replace("첫 수업은 온라인으로", "첫 수업은 대면으로"));
    *setup.fake.first_view.lock().unwrap() =
        Some(FIRST_VIEW.replace("9월 1일 (화) 09:00", "날짜 없음"));
    setup.fake.clear();
    run(&setup).await.unwrap();
    assert_eq!(views_of(&setup, "9000001"), 1);

    setup.fake.clear();
    run(&setup).await.unwrap();
    assert_eq!(
        views_of(&setup, "9000001"),
        0,
        "the unchanged row is not viewed again"
    );
}

#[tokio::test]
async fn a_transient_notice_failure_still_fails_the_course_and_keeps_the_seed_open() {
    let setup = setup(Some("right"));
    setup.fake.failing.lock().unwrap().push(VIEW);
    let error = run(&setup).await.unwrap_err();
    assert!(error.contains("자료구조실습"), "{error}");
    {
        let store = setup.store.lock().unwrap();
        assert!(!store.seed_complete(SOURCE_ID).unwrap());
        // Not a skipped notice: the next sync tries it again.
        assert_eq!(store.source(SOURCE_ID).unwrap().skipped_count, 0);
    }
    // The deadlines were still read for the course whose notices failed.
    assert!(task_titles(&setup).contains(&"7000010".to_owned()));
    setup.fake.failing.lock().unwrap().clear();
    setup.fake.clear();
    run(&setup).await.unwrap();
    assert_eq!(views_of(&setup, "9000001"), 1);
    assert!(setup
        .store
        .lock()
        .unwrap()
        .seed_complete(SOURCE_ID)
        .unwrap());
}

#[tokio::test]
async fn a_failed_todo_request_keeps_the_todo_only_rows_and_flags() {
    let setup = setup(Some("right"));
    run(&setup).await.unwrap();
    let before = task_titles(&setup);
    assert_eq!(before, ["6000001*", "7000010", "7000020*"]);
    setup
        .fake
        .failing
        .lock()
        .unwrap()
        .push("/ilos/mp/todo_list.acl");
    let error = run(&setup).await.unwrap_err();
    assert!(error.contains("할 일 목록"), "{error}");
    assert_eq!(task_titles(&setup), before);
}

#[tokio::test]
async fn a_successful_todo_list_still_replaces_the_rows() {
    let setup = setup(Some("right"));
    run(&setup).await.unwrap();
    // The quiz and the open assignment's flag are gone from the list.
    *setup.fake.todo.lock().unwrap() = Some(fixture("todo_empty.html"));
    run(&setup).await.unwrap();
    assert_eq!(task_titles(&setup), ["7000010", "7000020"]);
}

#[tokio::test]
async fn an_unrecognised_todo_page_keeps_the_todo_only_rows_and_flags() {
    let setup = setup(Some("right"));
    run(&setup).await.unwrap();
    let before = task_titles(&setup);
    *setup.fake.todo.lock().unwrap() = Some("<div>점검 중입니다</div>".into());
    let error = run(&setup).await.unwrap_err();
    assert!(error.contains("할 일 목록"), "{error}");
    assert_eq!(task_titles(&setup), before);
}

#[tokio::test]
async fn an_unrecognised_assignment_list_keeps_the_course_rows() {
    let setup = setup(Some("right"));
    run(&setup).await.unwrap();
    let before = task_titles(&setup);
    *setup.fake.activity.lock().unwrap() = Some("<div>점검 중입니다</div>".into());
    let error = run(&setup).await.unwrap_err();
    assert!(error.contains("자료구조실습"), "{error}");
    assert_eq!(task_titles(&setup), before);
}

#[tokio::test]
async fn an_assignment_list_without_assignments_clears_the_course_rows() {
    let setup = setup(Some("right"));
    run(&setup).await.unwrap();
    *setup.fake.activity.lock().unwrap() = Some(fixture("activity_empty.html"));
    *setup.fake.todo.lock().unwrap() = Some(fixture("todo_empty.html"));
    run(&setup).await.unwrap();
    assert!(task_titles(&setup).is_empty(), "{:?}", task_titles(&setup));
}

#[tokio::test]
async fn a_full_todo_page_is_incomplete_and_deletes_nothing() {
    let setup = setup(Some("right"));
    run(&setup).await.unwrap();
    let mut rows = String::new();
    for index in 0..50 {
        rows.push_str(&format!(
            "<a class=\"todo_wrap on\" href=\"javascript:goLecture('{COURSE}','test','5{index:06}')\"><div class=\"todo_title\"><span>[퀴즈]</span> 퀴즈 {index}</div><span class=\"todo_date\">11월 9일 (월) 23:59</span></a>"
        ));
    }
    *setup.fake.todo.lock().unwrap() = Some(rows);
    run(&setup).await.unwrap();
    let titles = task_titles(&setup);
    assert!(titles.contains(&"6000001*".to_owned()), "{titles:?}");
    assert!(titles.contains(&"7000020*".to_owned()), "{titles:?}");
    assert!(titles.contains(&"5000049*".to_owned()), "{titles:?}");
}

#[tokio::test]
async fn a_resource_url_reaches_only_the_route_of_its_kind() {
    let setup = setup(Some("right"));
    run(&setup).await.unwrap();
    let records = with_store(&setup.store, |s| {
        let id = s
            .archive_query(&ArchiveQuery {
                source_id: Some(SOURCE_ID.into()),
                ..ArchiveQuery::default()
            })?
            .items
            .iter()
            .find(|i| i.title == "[중요] 중간고사 범위 안내")
            .unwrap()
            .id;
        Ok(s.document(id, None)?.resources)
    })
    .unwrap();
    let base = |url: &str| {
        records
            .iter()
            .find(|r| r.url.contains(url))
            .unwrap()
            .clone()
    };
    let image = base("editor-file/0000/2026/SYNIMG01.png");
    let file = base("efile_download.acl?FILE_SEQ=SYNFILE01");
    let bytes = AtomicU64::new(0);
    let cancel = AtomicBool::new(false);
    let attempt = |mut record: crate::archive::model::ResourceRecord, url: &str| {
        record.url = format!("{}{url}", parser::ORIGIN);
        record.status = "pending".into();
        record
    };
    let status = |id: i64| with_store(&setup.store, |s| s.resource(id)).unwrap().status;

    // An image or attachment aimed at another read-only route: no request.
    setup.fake.clear();
    for record in [
        attempt(
            image.clone(),
            "/ilos/cls/st/report/report_view_form.acl?RT_SEQ=1",
        ),
        attempt(
            image.clone(),
            "/ilos/co/efile_download.acl?FILE_SEQ=SYNFILE01",
        ),
        attempt(
            file.clone(),
            "/ilos/cls/st/notice/notice_view_pop.acl?ARTL_NUM=1",
        ),
        attempt(
            file.clone(),
            "/ilosfiles/editor-file/0000/2026/SYNIMG01.png",
        ),
        attempt(file.clone(), "/ilos/co/efile_download.acl"),
    ] {
        download(
            &setup.connector,
            &setup.fake,
            &setup.store,
            &setup.root,
            &cancel,
            &record,
            &bytes,
        )
        .await
        .unwrap();
        assert_eq!(status(record.id), "unsupported", "{}", record.url);
    }
    assert!(
        setup.fake.requests().is_empty(),
        "{:?}",
        setup.fake.requests()
    );

    // A file type that is never stored is refused by its name alone: asking
    // for it would be an eClass view and use the job's byte budget.
    let mut script = file.clone();
    script.filename = "hw1.py".into();
    script.status = "pending".into();
    download(
        &setup.connector,
        &setup.fake,
        &setup.store,
        &setup.root,
        &cancel,
        &script,
        &bytes,
    )
    .await
    .unwrap();
    assert_eq!(status(script.id), "unsupported");
    assert!(setup.fake.requests().is_empty());
    assert_eq!(bytes.load(Ordering::Acquire), 0);

    // The normal routes still download.
    for record in [image, file] {
        let record = crate::archive::model::ResourceRecord {
            status: "pending".into(),
            ..record
        };
        let outcome = download(
            &setup.connector,
            &setup.fake,
            &setup.store,
            &setup.root,
            &cancel,
            &record,
            &bytes,
        )
        .await
        .unwrap();
        assert!(
            matches!(outcome, DownloadOutcome::Downloaded),
            "{outcome:?}"
        );
        assert_eq!(status(record.id), "downloaded");
    }
}
