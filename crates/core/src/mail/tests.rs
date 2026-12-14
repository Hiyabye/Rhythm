//! The read-only session against the scripted server (`fake.rs`); no test
//! here opens a network connection.
use super::{
    fake::{Commands, Login, Script},
    presets::find,
    session::{Folder, ReadOnlySession, Role},
    Error, COMMAND_TIMEOUT,
};

/// Commands that change server state; a read-only session sends none.
const WRITES: [&str; 13] = [
    "SELECT",
    "STORE",
    "UID",
    "COPY",
    "MOVE",
    "EXPUNGE",
    "APPEND",
    "CREATE",
    "DELETE",
    "RENAME",
    "SUBSCRIBE",
    "UNSUBSCRIBE",
    "CLOSE",
];

async fn login(script: Script) -> (Result<ReadOnlySession, Error>, Commands) {
    let commands = Commands::default();
    let stream = script.spawn(commands.clone());
    let session = ReadOnlySession::login(stream, "me@gmail.com", "app-password-123").await;
    (session, commands)
}

fn roles(folders: &[Folder]) -> Vec<(&str, Option<Role>, bool)> {
    folders
        .iter()
        .map(|folder| (folder.name.as_str(), folder.role, folder.selectable))
        .collect()
}

#[tokio::test]
async fn gmail_roles_come_from_special_use_not_localized_names() {
    let (session, commands) = login(Script::gmail_korean()).await;
    let mut session = session.unwrap();
    let folders = session.folders().await.unwrap();
    assert_eq!(
        roles(&folders),
        [
            ("INBOX", Some(Role::Inbox), true),
            ("[Gmail]", None, false),
            ("[Gmail]/&yATMtLz0rQDVaA-", Some(Role::All), true),
            ("[Gmail]/&x4TC3Lz0rQDVaA-", Some(Role::Drafts), true),
            ("[Gmail]/&vPSwuNO4ycDVaA-", Some(Role::Sent), true),
            ("[Gmail]/&wqTTOA-", Some(Role::Junk), true),
            ("[Gmail]/&vMTUXNO4ycDVaA-", Some(Role::Flagged), true),
            ("[Gmail]/&1zTJwNG1-", Some(Role::Trash), true),
        ]
    );
    // 중요 (`\Important`, RFC 8457) repeats INBOX and All Mail: not listed.
    assert_eq!(folders[0].delimiter.as_deref(), Some("/"));
    let examined = session.examine("[Gmail]/&vPSwuNO4ycDVaA-").await.unwrap();
    assert_eq!(examined.exists, 3);
    assert_eq!(examined.uid_validity, Some(1_700_000_001));
    assert_eq!(examined.uid_next, Some(42));
    session.logout().await.unwrap();
    assert_eq!(
        commands.all(),
        [
            "LOGIN \"me@gmail.com\"",
            "LIST \"\" *",
            "EXAMINE \"[Gmail]/&vPSwuNO4ycDVaA-\"",
            "LOGOUT",
        ]
    );
}

#[tokio::test]
async fn naver_english_names_get_roles_only_from_attributes() {
    let (session, commands) = login(Script::naver_english()).await;
    let mut session = session.unwrap();
    let folders = session.folders().await.unwrap();
    assert_eq!(
        roles(&folders),
        [
            ("INBOX", Some(Role::Inbox), true),
            ("Sent Messages", Some(Role::Sent), true),
            ("Drafts", Some(Role::Drafts), true),
            ("Deleted Messages", Some(Role::Trash), true),
            ("Spam", Some(Role::Junk), true),
            // Named like a role but unmarked: no role.
            ("Trash", None, true),
            ("Classes/CSE4100", None, true),
        ]
    );
    session.examine("INBOX").await.unwrap();
    session.logout().await.unwrap();
    for verb in commands.verbs() {
        assert!(!WRITES.contains(&verb.as_str()), "sent {verb}");
    }
    assert_eq!(commands.verbs(), ["LOGIN", "LIST", "EXAMINE", "LOGOUT"]);
}

#[tokio::test]
async fn a_refused_login_is_the_auth_error_with_the_preset_hint() {
    for login_reply in [
        Login::No("[AUTHENTICATIONFAILED] Invalid credentials (Failure)".into()),
        Login::Bad("[ALERT] Application-specific password required".into()),
    ] {
        let script = Script {
            login: login_reply,
            ..Script::gmail_korean()
        };
        let (session, commands) = login(script).await;
        let error = session.err().unwrap();
        assert_eq!(error, Error::Auth);
        let message = error.message(find("gmail").unwrap());
        assert_eq!(
            message,
            "Gmail 주소나 앱 비밀번호가 맞지 않습니다. Google 계정에서 만든 앱 비밀번호인지 확인해 주세요."
        );
        assert!(!message.contains("app-password-123"));
        assert_eq!(commands.verbs(), ["LOGIN"]);
    }
}

#[tokio::test]
async fn imap_turned_off_says_how_to_turn_it_on() {
    let script = Script {
        login: Login::No(
            "[ALERT] Your account is not enabled for IMAP use. Please visit your Gmail settings page and enable your account for IMAP access.".into(),
        ),
        ..Script::gmail_korean()
    };
    let (session, _) = login(script).await;
    let error = session.err().unwrap();
    assert_eq!(error, Error::ImapDisabled);
    let message = |id| error.message(find(id).unwrap());
    assert_eq!(
        message("gmail"),
        "Gmail에서 IMAP 사용이 꺼져 있습니다. Gmail 설정의 전달 및 POP/IMAP에서 IMAP 사용을 켜 주세요."
    );
    assert_eq!(
        message("naver"),
        "네이버 메일에서 IMAP 사용이 꺼져 있습니다. 네이버 메일 환경설정의 POP3/IMAP 설정에서 IMAP/SMTP 사용을 켜 주세요."
    );
    assert_eq!(
        message("daum"),
        "다음 메일에서 IMAP 사용이 꺼져 있습니다. 다음 메일 환경설정의 IMAP/POP3 설정에서 IMAP 사용을 켜 주세요."
    );
    // The school server has no switch the user can turn on.
    assert_eq!(
        message("sogang"),
        "서강대학교 메일에서 IMAP 사용이 꺼져 있습니다."
    );
}

#[tokio::test]
async fn a_korean_refusal_naming_the_imap_user_is_a_wrong_password() {
    let script = Script {
        login: Login::No("[AUTHENTICATIONFAILED] IMAP 사용자 인증에 실패했습니다".into()),
        ..Script::naver_english()
    };
    let (session, _) = login(script).await;
    assert_eq!(session.err(), Some(Error::Auth));
}

#[tokio::test]
async fn a_bye_greeting_or_a_closed_greeting_is_refused() {
    let script = Script {
        greeting: "* BYE Too many connections",
        ..Script::gmail_korean()
    };
    let (session, commands) = login(script).await;
    assert_eq!(session.err(), Some(Error::Server));
    assert!(commands.all().is_empty());
    let script = Script {
        greeting: "* PREAUTH Already logged in",
        ..Script::gmail_korean()
    };
    assert_eq!(login(script).await.0.err(), Some(Error::Server));
}

#[tokio::test]
async fn a_server_that_closes_mid_command_is_a_disconnect() {
    let script = Script {
        close_on: Some("LIST"),
        ..Script::naver_english()
    };
    let (session, commands) = login(script).await;
    let mut session = session.unwrap();
    assert_eq!(session.folders().await, Err(Error::Disconnected));
    assert_eq!(commands.verbs(), ["LOGIN", "LIST"]);

    let script = Script {
        close_on: Some("LOGIN"),
        ..Script::naver_english()
    };
    assert_eq!(login(script).await.0.err(), Some(Error::Disconnected));
}

#[tokio::test(start_paused = true)]
async fn a_hanging_server_times_out_each_command() {
    let script = Script {
        hang: true,
        ..Script::naver_english()
    };
    let started = tokio::time::Instant::now();
    let (session, _) = login(script).await;
    assert_eq!(session.err(), Some(Error::Timeout));
    assert!(started.elapsed() >= COMMAND_TIMEOUT);
    assert!(started.elapsed() < COMMAND_TIMEOUT * 2);
}

#[tokio::test]
async fn a_huge_folder_list_is_refused() {
    let names: Vec<&'static str> = (0..=super::session::MAX_FOLDERS)
        .map(|index| &*Box::leak(format!("Folder{index}").into_boxed_str()))
        .collect();
    let script = Script::accepting(
        names
            .into_iter()
            .map(|name| super::fake::entry("", name))
            .collect(),
    );
    let (session, _) = login(script).await;
    assert_eq!(session.unwrap().folders().await, Err(Error::Server));
}

#[tokio::test]
async fn folder_names_over_the_length_cap_are_skipped() {
    let longest: &'static str =
        Box::leak("L".repeat(super::session::MAX_NAME_BYTES).into_boxed_str());
    let too_long: &'static str = Box::leak(
        "X".repeat(super::session::MAX_NAME_BYTES + 1)
            .into_boxed_str(),
    );
    let script = Script::accepting(vec![
        super::fake::entry("", "INBOX"),
        super::fake::entry("", too_long),
        super::fake::entry("", longest),
    ]);
    let (session, _) = login(script).await;
    let folders = session.unwrap().folders().await.unwrap();
    let names: Vec<_> = folders.iter().map(|folder| folder.name.len()).collect();
    assert_eq!(names, [5, super::session::MAX_NAME_BYTES]);
}
