//! `App::mail()` with the in-memory vault and scripted IMAP servers; no test
//! here reaches a real mail server or keychain.
use super::super::{tests::config, App, TestNetwork};
use super::SyncOutcome;
use crate::{
    extensions::EMAIL,
    mail::{
        fake::{failing, Commands, Login, Script},
        Connector, Error,
    },
};
use std::path::Path;

fn open(root: &Path, connector: Connector) -> App {
    let app = App::open_in_dir_with_network(
        root.join("data"),
        &root.join("resources"),
        config(),
        TestNetwork::offline().with_mail(connector),
    )
    .unwrap();
    app.feed.postpone();
    app
}

async fn opened(root: &Path, connector: Connector) -> App {
    let app = open(root, connector);
    app.settings().set_extension(EMAIL, true).await.unwrap();
    app
}

fn password(app: &App, address: &str) -> Option<String> {
    app.mail.vault.load(address).unwrap()
}

const OFF: &str = "메일 확장 기능이 꺼져 있습니다.";

#[tokio::test]
async fn every_call_but_removal_is_refused_while_email_is_off() {
    let directory = tempfile::tempdir().unwrap();
    let (connector, commands) = Script::gmail_korean().connector();
    let app = open(directory.path(), connector);
    let mail = app.mail();
    assert_eq!(mail.presets().await.err().as_deref(), Some(OFF));
    assert_eq!(mail.accounts().await.err().as_deref(), Some(OFF));
    assert_eq!(
        mail.add_account("gmail", "me@gmail.com", "app-pw")
            .await
            .err()
            .as_deref(),
        Some(OFF)
    );
    // Removing works while off; there is no account here to remove.
    assert_eq!(
        mail.remove_account(1).await.err().as_deref(),
        Some("메일 계정을 찾을 수 없습니다.")
    );
    assert_eq!(mail.check_account(1).await.err().as_deref(), Some(OFF));
    assert_eq!(
        mail.set_password(1, "app-pw").await.err().as_deref(),
        Some(OFF)
    );
    assert!(commands.all().is_empty(), "no connection while off");
    assert!(password(&app, "me@gmail.com").is_none());
}

#[tokio::test]
async fn an_account_is_added_checked_and_removed_with_its_password() {
    let directory = tempfile::tempdir().unwrap();
    let (connector, commands) = Script::gmail_korean().connector();
    let app = opened(directory.path(), connector).await;
    let mail = app.mail();
    let ids: Vec<_> = mail.presets().await.unwrap().iter().map(|p| p.id).collect();
    assert_eq!(ids, ["naver", "daum", "gmail", "sogang"]);

    let account = mail
        .add_account("gmail", " Me@Gmail.com ", "abcd efgh ijkl mnop")
        .await
        .unwrap();
    assert_eq!(account.address, "me@gmail.com");
    // Nine LIST entries; 중요 (`\Important`) is not stored.
    assert_eq!(account.folders.len(), 8);
    assert_eq!(
        password(&app, "me@gmail.com").as_deref(),
        Some("abcd efgh ijkl mnop")
    );
    assert_eq!(
        mail.accounts().await.unwrap(),
        std::slice::from_ref(&account)
    );
    assert_eq!(commands.verbs(), ["LOGIN", "LIST", "LOGOUT"]);
    // The password never reaches the database or its journal.
    for file in ["rhythm.sqlite3", "rhythm.sqlite3-wal"] {
        let bytes = std::fs::read(directory.path().join("data").join(file)).unwrap_or_default();
        assert!(
            !bytes.windows(9).any(|window| window == b"abcd efgh"),
            "the password is in {file}"
        );
    }

    assert_eq!(
        mail.add_account("gmail", "me@gmail.com", "other-pw")
            .await
            .err()
            .as_deref(),
        Some("이미 추가한 메일 계정입니다.")
    );
    assert_eq!(
        password(&app, "me@gmail.com").as_deref(),
        Some("abcd efgh ijkl mnop")
    );

    let checked = mail.check_account(account.id).await.unwrap();
    assert!(checked.last_error.is_none());
    assert_eq!(checked.folders, account.folders);

    mail.remove_account(account.id).await.unwrap();
    assert!(mail.accounts().await.unwrap().is_empty());
    assert!(password(&app, "me@gmail.com").is_none());
    assert_eq!(
        mail.check_account(account.id).await.err().as_deref(),
        Some("메일 계정을 찾을 수 없습니다.")
    );
    for verb in commands.verbs() {
        assert!(
            ["LOGIN", "LIST", "LOGOUT"].contains(&verb.as_str()),
            "sent {verb}"
        );
    }
    app.shutdown().await;
}

#[tokio::test]
async fn a_failed_login_saves_nothing() {
    let directory = tempfile::tempdir().unwrap();
    let script = Script {
        login: Login::No("[AUTHENTICATIONFAILED] Invalid credentials".into()),
        ..Script::naver_english()
    };
    let (connector, _) = script.connector();
    let app = opened(directory.path(), connector).await;
    let error = app
        .mail()
        .add_account("naver", "me@naver.com", "wrong-pw")
        .await
        .unwrap_err();
    assert_eq!(
        error,
        "네이버 메일 주소나 앱 비밀번호가 맞지 않습니다. 네이버에서 만든 앱 비밀번호인지, 메일 환경설정에서 IMAP 사용을 켰는지 확인해 주세요."
    );
    assert!(!error.contains("wrong-pw"));
    assert!(app.mail().accounts().await.unwrap().is_empty());
    assert!(password(&app, "me@naver.com").is_none());
    app.shutdown().await;
}

#[tokio::test]
async fn a_reentered_password_is_logged_in_before_it_replaces_the_stored_one() {
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };
    let directory = tempfile::tempdir().unwrap();
    let refuse = Arc::new(AtomicBool::new(false));
    let script = Script::naver_english();
    let connector = {
        let refuse = refuse.clone();
        let script = script.clone();
        Connector::scripted(move |_| {
            let mut script = script.clone();
            if refuse.load(Ordering::SeqCst) {
                script.login = Login::No("[AUTHENTICATIONFAILED] Invalid credentials".into());
            }
            let stream = script.spawn(Commands::default());
            Box::pin(async move { Ok(stream) })
        })
    };
    let app = opened(directory.path(), connector).await;
    let mail = app.mail();
    let account = mail
        .add_account("naver", "me@naver.com", "old-pw")
        .await
        .unwrap();
    assert_eq!(
        mail.set_password(9_999, "new-pw").await.unwrap_err(),
        "메일 계정을 찾을 수 없습니다."
    );
    assert_eq!(
        mail.set_password(account.id, "bad\npw").await.unwrap_err(),
        "비밀번호에는 영문, 숫자, 기호와 공백만 쓸 수 있습니다."
    );
    assert_eq!(password(&app, "me@naver.com").as_deref(), Some("old-pw"));
    // A refused login saves nothing and is recorded on the account.
    refuse.store(true, Ordering::SeqCst);
    let refused = mail.set_password(account.id, "wrong-pw").await.unwrap_err();
    assert!(refused.starts_with("네이버 메일 주소나 앱 비밀번호가 맞지 않습니다."));
    assert_eq!(password(&app, "me@naver.com").as_deref(), Some("old-pw"));
    let listed = mail.accounts().await.unwrap();
    assert_eq!(listed[0].last_error.as_deref(), Some(refused.as_str()));
    // A login that works replaces the stored password and clears the error.
    refuse.store(false, Ordering::SeqCst);
    let updated = mail.set_password(account.id, "new-pw").await.unwrap();
    assert!(updated.last_error.is_none());
    assert_eq!(updated.folders, account.folders);
    assert_eq!(password(&app, "me@naver.com").as_deref(), Some("new-pw"));
    assert!(mail.accounts().await.unwrap()[0].last_error.is_none());
    app.shutdown().await;
}

#[tokio::test]
async fn a_missing_stored_password_is_guided_back_through_reentry() {
    let directory = tempfile::tempdir().unwrap();
    let (connector, _) = Script::naver_english().connector();
    let app = opened(directory.path(), connector).await;
    let mail = app.mail();
    let account = mail
        .add_account("naver", "me@naver.com", "old-pw")
        .await
        .unwrap();
    app.mail.vault.clear("me@naver.com").unwrap();
    let SyncOutcome::Done { accounts } = mail.sync(Some(account.id)).await.unwrap() else {
        panic!("no other sync runs");
    };
    assert_eq!(
        accounts[0].error.as_deref(),
        Some("저장된 비밀번호가 없습니다. 비밀번호를 다시 입력해 주세요.")
    );
    assert!(password(&app, "me@naver.com").is_none());
    let recovered = mail.set_password(account.id, "new-pw").await.unwrap();
    assert!(recovered.last_error.is_none());
    assert_eq!(password(&app, "me@naver.com").as_deref(), Some("new-pw"));
    app.shutdown().await;
}

#[tokio::test]
async fn invalid_input_never_connects() {
    let directory = tempfile::tempdir().unwrap();
    let (connector, commands) = Script::gmail_korean().connector();
    let app = opened(directory.path(), connector).await;
    let mail = app.mail();
    assert_eq!(
        mail.add_account("outlook", "me@outlook.com", "pw")
            .await
            .err()
            .as_deref(),
        Some("지원하지 않는 메일 서비스입니다.")
    );
    assert!(mail
        .add_account("sogang", "me@gmail.com", "pw")
        .await
        .unwrap_err()
        .starts_with("서강대학교 메일 주소(@sogang.ac.kr)"));
    assert!(mail.add_account("gmail", "me@gmail.com", "").await.is_err());
    assert!(commands.all().is_empty());
    app.shutdown().await;
}

#[tokio::test]
async fn a_failed_check_is_recorded_and_a_later_success_clears_it() {
    let directory = tempfile::tempdir().unwrap();
    let healthy = Script::naver_english().spawn(Commands::default());
    // The first connection works (the add); the next fails, then works again.
    let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let healthy = std::sync::Mutex::new(Some(healthy));
    let counter = calls.clone();
    let connector = Connector::scripted(move |_| {
        let call = counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let stream = if call == 1 {
            Err(Error::Timeout)
        } else {
            Ok(healthy
                .lock()
                .unwrap()
                .take()
                .unwrap_or_else(|| Script::naver_english().spawn(Commands::default())))
        };
        Box::pin(async move { stream })
    });
    let app = opened(directory.path(), connector).await;
    let mail = app.mail();
    let account = mail
        .add_account("naver", "me@naver.com", "app-pw")
        .await
        .unwrap();
    let error = mail.check_account(account.id).await.unwrap_err();
    assert_eq!(
        error,
        "네이버 메일 서버가 응답하지 않습니다. 잠시 뒤 다시 시도해 주세요."
    );
    let listed = mail.accounts().await.unwrap();
    assert_eq!(listed[0].last_error.as_deref(), Some(error.as_str()));
    assert_eq!(
        listed[0].folders.len(),
        7,
        "a failed check keeps the folders"
    );
    let checked = mail.check_account(account.id).await.unwrap();
    assert!(checked.last_error.is_none());
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 3);
    app.shutdown().await;
}

#[tokio::test]
async fn an_unreachable_server_saves_nothing() {
    let directory = tempfile::tempdir().unwrap();
    let app = opened(directory.path(), failing(Error::Tls)).await;
    assert_eq!(
        app.mail()
            .add_account("sogang", "me@sogang.ac.kr", "pw")
            .await
            .err()
            .as_deref(),
        Some("서강대학교 메일 서버와 보안 연결을 맺지 못했습니다.")
    );
    assert!(app.mail().accounts().await.unwrap().is_empty());
    assert!(password(&app, "me@sogang.ac.kr").is_none());
    app.shutdown().await;
}

#[tokio::test]
async fn an_account_can_be_removed_while_email_is_off_without_connecting() {
    let directory = tempfile::tempdir().unwrap();
    let (connector, commands) = Script::gmail_korean().connector();
    let app = opened(directory.path(), connector).await;
    let account = app
        .mail()
        .add_account("gmail", "me@gmail.com", "app-pw")
        .await
        .unwrap();
    let sent = commands.all().len();
    app.settings().set_extension(EMAIL, false).await.unwrap();
    app.mail().remove_account(account.id).await.unwrap();
    assert!(password(&app, "me@gmail.com").is_none());
    assert_eq!(commands.all().len(), sent, "a removal sends nothing");
    app.settings().set_extension(EMAIL, true).await.unwrap();
    assert!(app.mail().accounts().await.unwrap().is_empty());
    app.shutdown().await;
}

#[tokio::test]
async fn turning_email_off_keeps_accounts_and_passwords() {
    let directory = tempfile::tempdir().unwrap();
    let (connector, _) = Script::naver_english().connector();
    let app = opened(directory.path(), connector).await;
    let account = app
        .mail()
        .add_account("naver", "me@naver.com", "app-pw")
        .await
        .unwrap();
    app.settings().set_extension(EMAIL, false).await.unwrap();
    assert_eq!(app.mail().accounts().await.err().as_deref(), Some(OFF));
    app.settings().set_extension(EMAIL, true).await.unwrap();
    assert_eq!(app.mail().accounts().await.unwrap(), [account]);
    assert_eq!(password(&app, "me@naver.com").as_deref(), Some("app-pw"));
    app.shutdown().await;
}
