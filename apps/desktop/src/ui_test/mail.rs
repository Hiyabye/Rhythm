//! 메일 (#586): the page and the settings pane over core's mail handle,
//! with scripted IMAP servers (`mail::fake`) and the in-memory vault; no
//! test reaches a mail server or the keychain.

use super::*;
use crate::nav::Pane;
use rhythm_core::{
    app::TestNetwork,
    mail::{
        fake::{entry, Commands, Login, Mailbox, Message, Script},
        presets::PRESETS,
        Connector,
    },
};
use std::sync::atomic::AtomicUsize;

pub(super) const ADDRESS: &str = "me@naver.com";
const SCHOLARSHIP: &str = "장학금 신청 안내";
const MEETING: &str = "학생회 회의록";
pub(super) const REPORT: &str = "과제 보고서 제출";
const LARGE: &str = "대용량 자료 공유";
const SENT: &str = "교수님께 드리는 질문";
const ADDED: &str = "메일 계정을 추가했습니다.";

fn today() -> jiff::civil::Date {
    jiff::ZonedDateTime::now().date()
}

fn plain(subject: &str, from: &str, body: &str) -> Vec<u8> {
    format!(
        "From: {from}\r\nTo: {ADDRESS}\r\nSubject: =?UTF-8?B?{}?=\r\n\
         Date: Mon, 14 Dec 2026 09:00:00 +0900\r\n\
         Content-Type: text/plain; charset=utf-8\r\n\r\n{body}\r\n",
        base64(subject)
    )
    .into_bytes()
}

/// A message with an HTML body and one attached PDF.
fn with_attachment(subject: &str) -> Vec<u8> {
    format!(
        "From: 조교 <ta@sogang.ac.kr>\r\nTo: {ADDRESS}\r\nSubject: =?UTF-8?B?{}?=\r\n\
         Date: Mon, 14 Dec 2026 10:00:00 +0900\r\nMIME-Version: 1.0\r\n\
         Content-Type: multipart/mixed; boundary=\"b1\"\r\n\r\n\
         --b1\r\nContent-Type: text/html; charset=utf-8\r\n\r\n\
         <p>보고서를 <a href=\"https://www.sogang.ac.kr/\">학교 사이트</a>에 올려 주세요.</p>\r\n\
         --b1\r\nContent-Type: application/pdf; name=\"report.pdf\"\r\n\
         Content-Disposition: attachment; filename=\"report.pdf\"\r\n\
         Content-Transfer-Encoding: base64\r\n\r\nJVBERi0xLjQK\r\n--b1--\r\n",
        base64(subject)
    )
    .into_bytes()
}

/// A plain-text message to an arbitrary `To` header, for the recipient line.
fn plain_to(subject: &str, to: &str, body: &str) -> Vec<u8> {
    format!(
        "From: 학생회 <c@sogang.ac.kr>\r\nTo: {to}\r\nSubject: =?UTF-8?B?{}?=\r\n\
         Date: Mon, 14 Dec 2026 09:00:00 +0900\r\n\
         Content-Type: text/plain; charset=utf-8\r\n\r\n{body}\r\n",
        base64(subject)
    )
    .into_bytes()
}

/// A plain-text message with both `To` and `Cc`, for the reader's lines.
fn plain_to_cc(subject: &str, to: &str, cc: &str, body: &str) -> Vec<u8> {
    format!(
        "From: 학생회 <c@sogang.ac.kr>\r\nTo: {to}\r\nCc: {cc}\r\n\
         Subject: =?UTF-8?B?{}?=\r\n\
         Date: Mon, 14 Dec 2026 09:00:00 +0900\r\n\
         Content-Type: text/plain; charset=utf-8\r\n\r\n{body}\r\n",
        base64(subject)
    )
    .into_bytes()
}

fn base64(text: &str) -> String {
    const TABLE: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let bytes = text.as_bytes();
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, byte)| n | u32::from(*byte) << (16 - 8 * i));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(TABLE[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// Naver's folders with the inbox holding four messages (one with an
/// attachment, one over the 10 MiB cap) and 보낸편지함 one.
pub(super) fn naver(login: Login) -> Script {
    let mut script = Script::accepting(vec![
        entry("", "INBOX"),
        entry("\\Sent", "Sent Messages"),
        entry("\\Trash", "Deleted Messages"),
    ]);
    script.login = login;
    let day = today();
    let mut large = Message::new(4, day, plain(LARGE, "a@naver.com", "큰 파일"));
    large.size = Some(11 * 1024 * 1024);
    script.mailboxes.set(
        "INBOX",
        Mailbox {
            uid_validity: 1,
            messages: vec![
                Message::new(
                    1,
                    day,
                    plain(SCHOLARSHIP, "장학팀 <s@sogang.ac.kr>", "신청 기간"),
                ),
                Message::new(
                    2,
                    day,
                    plain(MEETING, "학생회 <c@sogang.ac.kr>", "회의 내용"),
                )
                .flags(&["\\Seen"]),
                Message::new(3, day, with_attachment(REPORT)),
                large,
            ],
        },
    );
    script.mailboxes.set(
        "Sent Messages",
        Mailbox {
            uid_validity: 1,
            messages: vec![Message::new(5, day, plain(SENT, ADDRESS, "질문 드립니다"))],
        },
    );
    script
}

fn network(connector: Connector) -> TestNetwork {
    TestNetwork::offline().with_mail(connector)
}

async fn open(cx: &mut TestAppContext, script: Script) -> (Harness, Commands) {
    let (connector, commands) = script.connector();
    let harness = Harness::open(
        cx,
        Start {
            extensions: &[extensions::EMAIL],
            network: Some(network(connector)),
            ..Start::default()
        },
    )
    .await;
    (harness, commands)
}

/// Adds the account through core and, with `sync`, fetches its mail.
fn seed(harness: &Harness, sync: bool) {
    harness.core(async |app| app.mail().add_account("naver", ADDRESS, "app-pw").await);
    if sync {
        harness.core(async |app| app.mail().sync(None).await);
    }
}

fn go(harness: &Harness, cx: &mut TestAppContext, page: Page) {
    let view = harness.view.upgrade().expect("the main window is open");
    cx.update(|cx| {
        view.update(cx, |view, cx| {
            view.navigate(page, String::new(), String::new(), cx)
        })
    });
}

/// The mail rows of the open list, top to bottom, by subject.
fn subjects(window: &mut Window) -> Vec<String> {
    row_titles(window)
}

fn label_of(window: &mut Window, id: &'static str) -> Option<String> {
    window
        .try_find(id)
        .and_then(|node| node.label().or(node.value()).map(str::to_owned))
}

fn guide(preset: &str) -> &'static str {
    PRESETS
        .iter()
        .find(|item| item.id == preset)
        .expect("a known preset")
        .guide
}

fn detail_shown(window: &Window, text: &str) -> bool {
    window
        .find_all_by_role(Role::Label)
        .iter()
        .any(|node| node.value().is_some_and(|value| value.contains(text)))
}

#[gpui_kit::test]
async fn the_page_and_pane_appear_only_while_email_is_on(cx: &mut TestAppContext) {
    let (harness, _) = open(cx, naver(Login::Accept)).await;
    harness
        .until(cx, |window, _| {
            window.within("sidebar").try_find_by_label("메일").is_some()
        })
        .await;
    go(&harness, cx, Page::Settings(Pane::Extensions));
    harness
        .until(cx, |window, _| shown(window, "메일 사용 설정"))
        .await;
    harness.read(cx, |window, _| {
        // The pane list holds 메일 next to the other personal accounts.
        assert_eq!(
            window.within("page").find_by_label("메일").role(),
            Some(Role::Button)
        );
    });
    harness.core(async |app| app.settings().set_extension(extensions::EMAIL, false).await);
    harness.reload(cx);
    harness
        .until(cx, |window, _| {
            window.within("sidebar").try_find_by_label("메일").is_none() && !shown(window, "메일")
        })
        .await;
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn the_mail_entry_counts_unread_inbox_mail(cx: &mut TestAppContext) {
    let (harness, _) = open(cx, naver(Login::Accept)).await;
    harness.read(cx, |window, _| {
        assert_eq!(super::entry(window, "메일").description(), None);
    });
    seed(&harness, true);
    harness.reload(cx);
    // Three of INBOX's four are unread; 보낸편지함 does not count.
    harness
        .until(cx, |window, _| {
            super::entry(window, "메일").description() == Some("읽지 않은 메일 3개")
        })
        .await;
    harness.finish(cx).await;
}

async fn mail_form(cx: &mut TestAppContext) -> Harness {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Settings(Pane::Mail),
            extensions: &[extensions::EMAIL],
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| shown(window, "메일 계정 추가"))
        .await;
    harness
}

#[gpui_kit::test]
async fn a_pasted_app_password_loses_its_line_breaks_and_keeps_its_spaces(cx: &mut TestAppContext) {
    let harness = mail_form(cx).await;
    harness.read(cx, |window, cx| {
        click_in(window, "page", "메일 주소", cx);
        window.input(ADDRESS, cx);
    });
    harness
        .until(cx, |window, _| {
            window.try_find_by_label("앱 비밀번호").is_some()
        })
        .await;
    harness.read(cx, |window, cx| {
        click_in(window, "page", "앱 비밀번호", cx);
        paste(window, "pa ss\r\n", cx);
    });
    let view = harness.view.clone();
    let password = harness.read(cx, |_, cx| {
        let view = view.upgrade().expect("the main window is open");
        let pane = view.read(cx).mail_pane().expect("the pane is open").clone();
        pane.read(cx).password_for_test(cx)
    });
    assert_eq!(password, "pa ss");
    // Never press 추가: it would log in.
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn the_address_field_keeps_gpui_kits_paste(cx: &mut TestAppContext) {
    let harness = mail_form(cx).await;
    harness.read(cx, |window, cx| {
        click_in(window, "page", "메일 주소", cx);
        paste(window, "me\r\n@naver.com", cx);
    });
    harness.read(cx, |window, _| {
        // Not a password field: each pasted line break becomes a space.
        assert_eq!(
            window.find_by_label("메일 주소").value(),
            Some("me @naver.com")
        );
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn an_account_is_added_after_a_refused_password_and_the_field_is_cleared(
    cx: &mut TestAppContext,
) {
    // The first login is refused, every later one accepted.
    let logins = Arc::new(AtomicUsize::new(0));
    let commands = Commands::default();
    let connector = {
        let (logins, commands) = (logins.clone(), commands.clone());
        Connector::scripted(move |_| {
            let first = logins.fetch_add(1, Ordering::SeqCst) == 0;
            let script = naver(if first {
                Login::No("[AUTHENTICATIONFAILED] Invalid credentials".into())
            } else {
                Login::Accept
            });
            let commands = commands.clone();
            Box::pin(async move { Ok(script.spawn(commands)) })
        })
    };
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Settings(Pane::Mail),
            extensions: &[extensions::EMAIL],
            network: Some(network(connector)),
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| shown(window, "메일 계정 추가"))
        .await;
    let password = "앱 비밀번호";
    let view = harness.view.clone();
    let empty = move |cx: &App| {
        let view = view.upgrade().expect("the main window is open");
        let pane = view.read(cx).mail_pane().expect("the pane is open").clone();
        pane.read(cx).password_for_test(cx).is_empty()
    };
    harness.read(cx, |window, cx| {
        click_in(window, "page", "메일 주소", cx);
        window.input(ADDRESS, cx);
        click_in(window, "page", password, cx);
        window.input("wrong-pw", cx);
    });
    harness
        .until(cx, |window, _| enabled(window, "메일 계정 추가"))
        .await;
    harness.read(cx, |window, cx| {
        assert!(!empty(cx), "the typed password is in the field");
        click_in(window, "page", "메일 계정 추가", cx);
    });
    harness
        .until(cx, |window, _| window.try_find("mail-pane-error").is_some())
        .await;
    harness.read(cx, |window, cx| {
        let error = label_of(window, "mail-pane-error").unwrap();
        assert!(
            error.starts_with("네이버 메일 주소나 앱 비밀번호가 맞지 않습니다."),
            "{error}"
        );
        assert!(!error.contains("wrong-pw"));
        assert!(empty(cx), "the refused password is gone from the field");
        assert_eq!(window.find_by_label("메일 주소").value(), Some(ADDRESS));
    });
    // Focus left the disabled 추가 for the password field, to type again.
    harness
        .until(cx, |window, _| focused(window.find_by_label(password)))
        .await;
    // Enter in the field adds, once the frame of the typing has passed
    // (an Enter in that frame commits an IME syllable instead).
    harness.read(cx, |window, cx| window.input("right-pw", cx));
    harness.read(cx, |window, cx| window.simulate_next_frame(cx));
    cx.run_until_parked();
    harness.press(cx, "enter");
    harness
        .until(cx, |window, _| {
            shown(window, &format!("{ADDRESS} 계정 삭제"))
        })
        .await;
    harness.read(cx, |window, cx| {
        assert!(empty(cx));
        assert!(shown(window, ADDED));
        assert!(shown(window, "메일 보기"));
        assert!(window
            .find_by_label("메일 주소")
            .value()
            .is_none_or(str::is_empty));
    });
    // Ready for another account.
    harness
        .until(cx, |window, _| focused(window.find_by_label("메일 주소")))
        .await;
    let accounts = harness.core(async |app| app.mail().accounts().await);
    assert_eq!(accounts.len(), 1);
    assert!(!commands
        .all()
        .iter()
        .any(|command| command.contains("right-pw")));
    // The save notice leads to the page the new account is for.
    harness.read(cx, |window, cx| click(window, "메일 보기", cx));
    harness
        .until(cx, |window, _| {
            title(window).as_deref() == Some("메일")
                && window.try_find("settings-pane-title").is_none()
        })
        .await;
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn removing_an_account_asks_first_and_focus_moves_on(cx: &mut TestAppContext) {
    let (harness, _) = open(cx, naver(Login::Accept)).await;
    seed(&harness, false);
    let other = "me@daum.net";
    harness.core(async |app| app.mail().add_account("daum", other, "app-pw").await);
    go(&harness, cx, Page::Settings(Pane::Mail));
    let remove = format!("{ADDRESS} 계정 삭제");
    let remove_other = format!("{other} 계정 삭제");
    harness.until(cx, |window, _| shown(window, &remove)).await;
    for answer in ["cancel", "ok"] {
        harness.read(cx, |window, cx| click_in(window, "page", &remove, cx));
        harness
            .until(cx, |window, _| window.try_find(answer).is_some())
            .await;
        harness.read(cx, |window, cx| window.click(answer, cx));
        harness.until_dialog_closed(cx).await;
        if answer == "cancel" {
            cx.run_until_parked();
            assert_eq!(
                harness.core(async |app| app.mail().accounts().await).len(),
                2
            );
        }
    }
    // Focus goes to the next account's 삭제.
    harness
        .until(cx, |window, _| {
            !shown(window, &remove) && focused(window.find_by_label(&remove_other))
        })
        .await;
    assert_eq!(
        harness.core(async |app| app.mail().accounts().await).len(),
        1
    );
    // The last one leaves focus on the 계정 heading.
    harness.press(cx, "enter");
    harness
        .until(cx, |window, _| window.try_find("ok").is_some())
        .await;
    harness.read(cx, |window, cx| window.click("ok", cx));
    harness.until_dialog_closed(cx).await;
    harness
        .until(cx, |window, _| {
            !shown(window, &remove_other) && focused(window.find("group-title-계정"))
        })
        .await;
    assert!(harness
        .core(async |app| app.mail().accounts().await)
        .is_empty());
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn the_auto_sync_switch_persists(cx: &mut TestAppContext) {
    let (harness, _) = open(cx, naver(Login::Accept)).await;
    go(&harness, cx, Page::Settings(Pane::Mail));
    let switch = "15분마다 메일 받기";
    harness.until(cx, |window, _| enabled(window, switch)).await;
    for on in [true, false] {
        harness.read(cx, |window, cx| click_in(window, "page", switch, cx));
        harness
            .until(cx, |window, _| {
                window.find_by_label(switch).checked() == Some(on) && enabled(window, switch)
            })
            .await;
        assert_eq!(harness.core(async |app| app.mail().auto_sync().await), on);
        if on {
            // A pane opened again reads the stored switch.
            go(&harness, cx, Page::Settings(Pane::General));
            go(&harness, cx, Page::Settings(Pane::Mail));
            harness
                .until(cx, |window, _| {
                    window.try_find_by_label(switch).and_then(|s| s.checked()) == Some(true)
                })
                .await;
        }
    }
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn the_new_mail_switch_nests_under_auto_sync_and_persists(cx: &mut TestAppContext) {
    let (harness, _) = open(cx, naver(Login::Accept)).await;
    go(&harness, cx, Page::Settings(Pane::Mail));
    let auto = "15분마다 메일 받기";
    let switch = "새 메일 알림";
    harness.until(cx, |window, _| enabled(window, auto)).await;
    harness.read(cx, |window, _| {
        let node = window.find_by_label(switch);
        assert_eq!(node.role(), Some(Role::Switch));
        assert_eq!(node.checked(), Some(false), "off by default");
        // It only announces mail from the automatic sync, which is off.
        assert_eq!(window.find_by_label(auto).checked(), Some(false));
        assert_eq!(node.disabled(), Some(true));
    });
    // With 알림·백그라운드 off, the dependency line says where to turn it on.
    harness
        .until(cx, |window, _| shown(window, "확장 기능 설정 열기"))
        .await;
    harness.read(cx, |window, cx| {
        click_in(window, "page", "확장 기능 설정 열기", cx)
    });
    harness
        .until(cx, |window, _| {
            label_of(window, "settings-pane-title").as_deref() == Some("확장 기능")
        })
        .await;
    go(&harness, cx, Page::Settings(Pane::Mail));
    harness
        .until(cx, |window, _| {
            window.try_find_by_label(auto).and_then(|s| s.checked()) == Some(false)
                && window.try_find_by_label(switch).and_then(|s| s.disabled()) == Some(true)
        })
        .await;
    // Turning automatic sync on makes the nested switch usable.
    harness.read(cx, |window, cx| click_in(window, "page", auto, cx));
    harness
        .until(cx, |window, _| {
            window.find_by_label(auto).checked() == Some(true)
                && window.find_by_label(switch).disabled() != Some(true)
        })
        .await;
    assert!(harness.core(async |app| app.mail().auto_sync().await));
    for on in [true, false] {
        harness.read(cx, |window, cx| click_in(window, "page", switch, cx));
        harness
            .until(cx, |window, _| {
                window.find_by_label(switch).checked() == Some(on) && enabled(window, switch)
            })
            .await;
        assert_eq!(harness.core(async |app| app.mail().notify().await), on);
        if on {
            // A pane opened again reads the stored switch.
            go(&harness, cx, Page::Settings(Pane::General));
            go(&harness, cx, Page::Settings(Pane::Mail));
            harness
                .until(cx, |window, _| {
                    window.try_find_by_label(switch).and_then(|s| s.checked()) == Some(true)
                        && window
                            .try_find_by_label(switch)
                            .is_some_and(|node| node.disabled() != Some(true))
                })
                .await;
        }
    }
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn the_add_form_derives_the_service_from_the_address(cx: &mut TestAppContext) {
    let harness = mail_form(cx).await;
    let view = harness.view.clone();
    let password_of = move |cx: &App| {
        let view = view.upgrade().expect("the main window is open");
        let pane = view.read(cx).mail_pane().expect("the pane is open").clone();
        pane.read(cx).password_for_test(cx)
    };
    harness.read(cx, |window, _| {
        assert!(
            window.try_find("mail-preset").is_none(),
            "no service choice"
        );
        assert!(window.try_find_by_label("비밀번호").is_some());
        assert!(window.try_find_by_label("앱 비밀번호").is_none());
        assert!(window.try_find("mail-preset-guide").is_none());
    });
    let select_all = harness.read(cx, |_, cx| {
        if cx.platform_info().is_mac() {
            "cmd-a"
        } else {
            "ctrl-a"
        }
    });
    harness.read(cx, |window, cx| {
        click_in(window, "page", "메일 주소", cx);
        window.input(ADDRESS, cx);
    });
    harness
        .until(cx, |window, _| {
            shown(window, guide("naver")) && window.try_find_by_label("앱 비밀번호").is_some()
        })
        .await;
    // An unknown domain shows no guide and asks for a plain password.
    harness.read(cx, |window, cx| {
        window.press(select_all, cx);
        window.input("someone@example.com", cx);
    });
    harness
        .until(cx, |window, _| {
            window.try_find("mail-preset-guide").is_none()
                && window.try_find_by_label("비밀번호").is_some()
                && window.try_find_by_label("앱 비밀번호").is_none()
        })
        .await;
    // Adding an unsupported service says so without a network attempt, and
    // the typed password is cleared like any other attempt.
    harness.read(cx, |window, cx| {
        click_in(window, "page", "비밀번호", cx);
        window.input("typed-pw", cx);
    });
    harness
        .until(cx, |window, _| enabled(window, "메일 계정 추가"))
        .await;
    harness.read(cx, |window, cx| {
        click_in(window, "page", "메일 계정 추가", cx);
    });
    harness
        .until(cx, |window, _| window.try_find("mail-pane-error").is_some())
        .await;
    harness.read(cx, |window, cx| {
        let error = label_of(window, "mail-pane-error").unwrap();
        assert!(
            error.starts_with("지원하지 않는 메일 서비스입니다."),
            "{error}"
        );
        assert_eq!(
            window.find_by_label("메일 주소").value(),
            Some("someone@example.com")
        );
        assert!(password_of(cx).is_empty());
    });
    harness
        .until(cx, |window, _| focused(window.find_by_label("비밀번호")))
        .await;
    // A supported domain brings its guide and password label back.
    harness.read(cx, |window, cx| {
        click_in(window, "page", "메일 주소", cx);
        window.press(select_all, cx);
        window.input("someone@sogang.ac.kr", cx);
    });
    harness
        .until(cx, |window, _| shown(window, guide("sogang")))
        .await;
    harness.read(cx, |window, _| {
        assert!(window.try_find_by_label("비밀번호").is_some());
        assert!(window.try_find_by_label("앱 비밀번호").is_none());
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn accounts_come_first_and_the_add_form_opens_behind_its_button(cx: &mut TestAppContext) {
    let (harness, _) = open(cx, naver(Login::Accept)).await;
    seed(&harness, false);
    go(&harness, cx, Page::Settings(Pane::Mail));
    let remove = format!("{ADDRESS} 계정 삭제");
    harness.until(cx, |window, _| shown(window, &remove)).await;
    harness.read(cx, |window, _| {
        assert!(
            window.try_find_by_label("메일 주소").is_none(),
            "the add form starts closed"
        );
        assert!(shown(window, "+ 계정 추가"));
        assert!(!shown(window, "메일 계정 추가"));
        assert!(
            !shown(window, &format!("{ADDRESS} 연결 확인")),
            "a healthy account has no check button"
        );
    });
    harness.read(cx, |window, cx| click_in(window, "page", "+ 계정 추가", cx));
    harness
        .until(cx, |window, _| {
            window.try_find_by_label("메일 주소").is_some()
                && focused(window.find_by_label("메일 주소"))
        })
        .await;
    harness.settle_motion(cx);
    harness.read(cx, |window, _| {
        assert!(!shown(window, "+ 계정 추가"));
    });
    harness.read(cx, |window, cx| {
        window.input(ADDRESS, cx);
    });
    harness
        .until(cx, |window, _| shown(window, guide("naver")))
        .await;
    harness.read(cx, |window, cx| {
        click_in(window, "page", "앱 비밀번호", cx);
        window.input("typed-pw", cx);
    });
    harness.read(cx, |window, cx| click_in(window, "page", "취소", cx));
    harness
        .until(cx, |window, _| {
            window.try_find_by_label("메일 주소").is_none()
                && shown(window, "+ 계정 추가")
                && focused(window.find_by_label("+ 계정 추가"))
        })
        .await;
    let view = harness.view.clone();
    harness.read(cx, |_, cx| {
        let view = view.upgrade().expect("the main window is open");
        let pane = view.read(cx).mail_pane().expect("the pane is open").clone();
        assert!(pane.read(cx).password_for_test(cx).is_empty());
    });
    assert_eq!(
        harness.core(async |app| app.mail().accounts().await).len(),
        1
    );
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn only_a_failed_account_offers_a_check_and_the_rest_stays_usable_while_it_waits(
    cx: &mut TestAppContext,
) {
    use std::sync::atomic::{AtomicBool, Ordering};

    let refuse = Arc::new(AtomicBool::new(false));
    let block = Arc::new(tokio::sync::Semaphore::new(0));
    let blocking = Arc::new(AtomicBool::new(false));
    let connector = {
        let refuse = refuse.clone();
        let block = block.clone();
        let blocking = blocking.clone();
        Connector::scripted(move |_| {
            let script = naver(if refuse.load(Ordering::SeqCst) {
                Login::No("[AUTHENTICATIONFAILED] Invalid credentials".into())
            } else {
                Login::Accept
            });
            let block = block.clone();
            let blocking = blocking.load(Ordering::SeqCst);
            Box::pin(async move {
                let _permit = if blocking {
                    block.acquire().await.ok()
                } else {
                    None
                };
                Ok(script.spawn(Commands::default()))
            })
        })
    };
    let harness = Harness::open(
        cx,
        Start {
            extensions: &[extensions::EMAIL],
            network: Some(network(connector)),
            ..Start::default()
        },
    )
    .await;
    harness.core(async |app| {
        app.mail()
            .add_account("naver", ADDRESS, "app-pw")
            .await
            .unwrap();
        app.mail()
            .add_account("daum", "ok@daum.net", "app-pw")
            .await
    });
    refuse.store(true, Ordering::SeqCst);
    harness.core(async |app| {
        let accounts = app.mail().accounts().await?;
        let id = accounts
            .iter()
            .find(|account| account.address == ADDRESS)
            .unwrap()
            .id;
        let _ = app.mail().check_account(id).await;
        Ok::<(), String>(())
    });
    refuse.store(false, Ordering::SeqCst);
    blocking.store(true, Ordering::SeqCst);
    go(&harness, cx, Page::Settings(Pane::Mail));
    let check = format!("{ADDRESS} 연결 확인");
    let other_remove = "ok@daum.net 계정 삭제";
    harness
        .until(cx, |window, _| {
            shown(window, &check) && shown(window, other_remove)
        })
        .await;
    harness.read(cx, |window, _| {
        assert!(
            !shown(window, "ok@daum.net 연결 확인"),
            "the healthy account offers no check"
        );
    });
    harness.read(cx, |window, cx| click_in(window, "page", &check, cx));
    harness
        .until(cx, |window, _| {
            window
                .try_find_by_label(&check)
                .is_some_and(|node| node.disabled() == Some(true))
        })
        .await;
    // While the check waits on the server, the switches and the other
    // account stay usable.
    harness.read(cx, |window, _| {
        assert!(enabled(window, other_remove));
        assert!(enabled(window, "15분마다 메일 받기"));
    });
    harness.read(cx, |window, cx| {
        click_in(window, "page", "15분마다 메일 받기", cx)
    });
    harness
        .until(cx, |window, _| {
            window.find_by_label("15분마다 메일 받기").checked() == Some(true)
        })
        .await;
    assert!(harness.core(async |app| app.mail().auto_sync().await));
    block.add_permits(1);
    blocking.store(false, Ordering::SeqCst);
    harness
        .until(cx, |window, _| {
            shown(window, "메일 서버에 연결했습니다.") && !shown(window, &check)
        })
        .await;
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn the_notify_dependency_points_to_notifications_only_while_they_are_off(
    cx: &mut TestAppContext,
) {
    let (connector, _) = naver(Login::Accept).connector();
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Settings(Pane::Mail),
            extensions: &[extensions::EMAIL, extensions::PROACTIVE],
            network: Some(network(connector)),
            ..Start::default()
        },
    )
    .await;
    let auto = "15분마다 메일 받기";
    let switch = "새 메일 알림";
    harness.until(cx, |window, _| enabled(window, auto)).await;
    harness.read(cx, |window, cx| click_in(window, "page", auto, cx));
    harness
        .until(cx, |window, _| {
            window.find_by_label(auto).checked() == Some(true) && enabled(window, switch)
        })
        .await;
    harness.read(cx, |window, _| {
        assert!(shown(window, "알림 설정 열기"));
        assert!(detail_shown(
            window,
            "알림·백그라운드에서 알림 활성화도 켜야 합니다."
        ));
    });
    harness.read(cx, |window, cx| {
        click_in(window, "page", "알림 설정 열기", cx)
    });
    harness
        .until(cx, |window, _| {
            label_of(window, "settings-pane-title").as_deref() == Some("알림·백그라운드")
        })
        .await;
    harness.read(cx, |window, _| {
        assert!(focused(window.find("settings-pane-title")));
    });
    // Turn global notifications on, as the 알림·백그라운드 pane would.
    harness.core(async |app| {
        let mut settings = app.settings().proactive().await?;
        settings.notifications_enabled = true;
        app.proactive().save(settings).await.map(|_| ())
    });
    go(&harness, cx, Page::Settings(Pane::Mail));
    harness.until(cx, |window, _| enabled(window, switch)).await;
    harness.read(cx, |window, _| {
        assert!(!shown(window, "알림 설정 열기"));
        assert!(!detail_shown(
            window,
            "알림·백그라운드에서 알림 활성화도 켜야 합니다."
        ));
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn a_new_mail_click_opens_the_mail_page_only_while_email_is_on(cx: &mut TestAppContext) {
    let (harness, _) = open(cx, naver(Login::Accept)).await;
    go(&harness, cx, Page::Today);
    harness
        .until(cx, |window, _| title(window).as_deref() == Some("오늘"))
        .await;
    harness.app.mail().click_notification_for_test();
    harness
        .until(cx, |window, _| title(window).as_deref() == Some("메일"))
        .await;
    go(&harness, cx, Page::Today);
    harness.core(async |app| app.settings().set_extension(extensions::EMAIL, false).await);
    harness.reload(cx);
    harness
        .until(cx, |window, _| {
            window.within("sidebar").try_find_by_label("메일").is_none()
        })
        .await;
    harness.app.mail().click_notification_for_test();
    harness.settle_motion(cx);
    harness.read(cx, |window, _| {
        assert_eq!(title(window).as_deref(), Some("오늘"));
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn folders_list_their_messages_and_the_reader_shows_one(cx: &mut TestAppContext) {
    let (harness, commands) = open(cx, naver(Login::Accept)).await;
    seed(&harness, true);
    go(&harness, cx, Page::Mail);
    harness
        .until(cx, |window, _| subjects(window).len() == 4)
        .await;
    harness.read(cx, |window, _| {
        let inbox = window.find_by_label("받은편지함");
        assert_eq!(inbox.selected(), Some(true));
        assert!(row(window, MEETING).label().unwrap().ends_with(" 읽음"));
        assert!(row(window, SCHOLARSHIP)
            .label()
            .unwrap()
            .ends_with(" 읽지 않음"));
        let report = row(window, REPORT)
            .description()
            .unwrap_or_default()
            .to_owned();
        assert!(report.contains("첨부 파일 있음"), "{report}");
        let large = row(window, LARGE)
            .description()
            .unwrap_or_default()
            .to_owned();
        assert!(large.contains("머리글만 저장"), "{large}");
        // The mark names no reason: a timed-out body is stored the same way (#738).
        assert!(!large.contains("큰"), "{large}");
    });
    harness.read(cx, |window, cx| click(window, "보낸편지함", cx));
    harness
        .until(cx, |window, _| subjects(window) == [SENT])
        .await;
    harness.read(cx, |window, cx| click(window, "받은편지함", cx));
    harness
        .until(cx, |window, _| subjects(window).len() == 4)
        .await;
    harness.read(cx, |window, cx| {
        let report = row(window, REPORT);
        click_on(window, &report, cx);
    });
    harness
        .until(cx, |window, _| {
            window.try_find("mail-attachments").is_some()
        })
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(label_of(window, "mail-subject").as_deref(), Some(REPORT));
        let from = label_of(window, "mail-from").unwrap();
        assert!(from.starts_with("보낸 사람 조교"), "{from}");
        assert!(label_of(window, "mail-to").unwrap().contains(ADDRESS));
        assert!(label_of(window, "mail-date").unwrap().starts_with("날짜 "));
        assert!(shown(window, "report.pdf · 9 B"));
        // Where to get the files stays in view; that Rhythm never fetches
        // them is the heading's ⓘ.
        assert!(window
            .try_find("첨부 파일은 메일 서비스에서 내려받을 수 있습니다.")
            .is_some());
        assert_eq!(
            window.find_by_label("첨부 파일 설명").role(),
            Some(Role::Button)
        );
        assert!(window.try_find("mail-body").is_some());
        assert!(window.try_find("mail-large-note").is_none());
    });
    harness.read(cx, |window, cx| click(window, "목록으로 돌아가기", cx));
    harness
        .until(cx, |window, _| subjects(window).len() == 4)
        .await;
    harness.read(cx, |window, cx| {
        let large = row(window, LARGE);
        click_on(window, &large, cx);
    });
    harness
        .until(cx, |window, _| window.try_find("mail-large-note").is_some())
        .await;
    harness.read(cx, |window, _| {
        assert!(window.try_find("mail-body").is_none());
    });
    // Reading sent nothing: every command is the sync's own, read-only.
    for command in commands.all() {
        let command = command.to_ascii_uppercase();
        assert!(
            !command.starts_with("SELECT") && !command.contains("STORE"),
            "{command}"
        );
        assert!(
            !command.contains("BODY[") || command.contains("BODY.PEEK["),
            "{command}"
        );
    }
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn the_reader_opens_the_services_webmail_in_the_browser(cx: &mut TestAppContext) {
    let (harness, _) = open(cx, naver(Login::Accept)).await;
    seed(&harness, true);
    go(&harness, cx, Page::Mail);
    harness
        .until(cx, |window, _| subjects(window).len() == 4)
        .await;
    harness.read(cx, |window, cx| {
        let report = row(window, REPORT);
        click_on(window, &report, cx);
    });
    harness
        .until(cx, |window, _| {
            window.try_find("mail-attachments").is_some()
        })
        .await;
    assert!(cx.opened_url().is_none());
    harness.read(cx, |window, cx| {
        let button = window.find_by_label("네이버 메일에서 열기");
        assert_eq!(button.role(), Some(Role::Button));
        click_on(window, &button, cx);
    });
    assert_eq!(cx.opened_url().as_deref(), Some("https://mail.naver.com/"));
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn opening_a_message_marks_it_read_here_only_and_keeps_the_server_count(
    cx: &mut TestAppContext,
) {
    let (harness, _) = open(cx, naver(Login::Accept)).await;
    seed(&harness, true);
    go(&harness, cx, Page::Mail);
    harness
        .until(cx, |window, _| subjects(window).len() == 4)
        .await;
    // Two adjacent unread rows, so 다음 메일 opens the second from the first.
    let pair = harness
        .read(cx, |window, _| {
            let order = subjects(window);
            (0..order.len().saturating_sub(1))
                .find(|i| {
                    row(window, &order[*i])
                        .label()
                        .is_some_and(|label| label.ends_with(" 읽지 않음"))
                        && row(window, &order[i + 1])
                            .label()
                            .is_some_and(|label| label.ends_with(" 읽지 않음"))
                })
                .map(|i| (order[i].clone(), order[i + 1].clone()))
        })
        .expect("two adjacent unread rows");
    let (first, second) = pair;
    harness.read(cx, |window, cx| {
        let target = row(window, &first);
        click_on(window, &target, cx);
    });
    harness
        .until(cx, |window, _| {
            window
                .try_find("mail-next")
                .is_some_and(|button| button.disabled() != Some(true))
        })
        .await;
    harness.read(cx, |window, cx| window.click("mail-next", cx));
    harness
        .until(cx, |window, _| {
            label_of(window, "mail-subject").as_deref() == Some(second.as_str())
        })
        .await;
    harness.press(cx, "escape");
    harness
        .until(cx, |window, _| {
            window.try_find("mail-subject").is_none() && focused(row(window, &second))
        })
        .await;
    harness.read(cx, |window, _| {
        for subject in [&first, &second] {
            let target = row(window, subject);
            let label = target.label().unwrap();
            assert!(label.ends_with(" 읽음"), "{label}");
        }
        // The folder keeps the server's unread number.
        assert_eq!(
            window
                .within("mail-folders")
                .find_by_label("받은편지함")
                .description(),
            Some("현재 페이지, 읽지 않은 메일 3통")
        );
    });
    // The server still reports both unread: only Rhythm's local state changed.
    let listed = || -> Vec<(String, bool, bool)> {
        harness.core(async |app| {
            let accounts = app.mail().accounts().await?;
            let inbox = accounts[0]
                .folders
                .iter()
                .find(|folder| folder.role == Some(rhythm_core::mail::session::Role::Inbox))
                .expect("the inbox")
                .id;
            let items = app.mail().messages(inbox, None, 50).await?;
            Ok(items
                .into_iter()
                .filter(|item| item.subject == first || item.subject == second)
                .map(|item| (item.subject, item.seen, item.opened))
                .collect())
        })
    };
    let rows = listed();
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().all(|(_, seen, _)| !seen), "{rows:?}");
    assert!(rows.iter().all(|(_, _, opened)| *opened), "{rows:?}");
    // Another sync keeps the local read state and the server's count.
    harness.core(async |app| app.mail().sync(None).await);
    let rows = listed();
    assert!(
        rows.iter().all(|(_, seen, opened)| !seen && *opened),
        "{rows:?}"
    );
    go(&harness, cx, Page::Today);
    harness
        .until(cx, |window, _| title(window).as_deref() == Some("오늘"))
        .await;
    go(&harness, cx, Page::Mail);
    harness
        .until(cx, |window, _| {
            subjects(window).len() == 4
                && [&first, &second].iter().all(|subject| {
                    row(window, subject)
                        .label()
                        .is_some_and(|label| label.ends_with(" 읽음"))
                })
        })
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(
            window
                .within("mail-folders")
                .find_by_label("받은편지함")
                .description(),
            Some("현재 페이지, 읽지 않은 메일 3통")
        );
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn refresh_syncs_and_says_when_a_sync_already_runs(cx: &mut TestAppContext) {
    // Clones share the folders, so the test changes them between syncs.
    let script = naver(Login::Accept);
    let (harness, _) = open(cx, script.clone()).await;
    seed(&harness, false);
    go(&harness, cx, Page::Mail);
    harness
        .until(cx, |window, _| {
            label_of(window, "mail-empty-title").as_deref() == Some("아직 받은 메일이 없습니다")
        })
        .await;
    harness.read(cx, |window, cx| click_in(window, "page", "지금 받기", cx));
    harness
        .until(cx, |window, _| {
            // The inbox's four and 보낸편지함's one.
            label_of(window, "mail-sync-result").as_deref() == Some("새 메일 5통")
                && subjects(window).len() == 4
        })
        .await;

    // A sync stuck on a message holds the one slot: 새로고침 does not wait.
    script.mailboxes.change("INBOX", |inbox| {
        let mut stuck = Message::new(9, today(), plain("멈춘 메일", "x@naver.com", "..."));
        stuck.stall = true;
        inbox.messages.push(stuck);
    });
    let fetches = script.body_fetches.clone();
    let before = *fetches.lock().unwrap();
    let app = harness.app.clone();
    let running = harness
        .runtime
        .spawn(async move { app.mail().sync(None).await });
    harness
        .until(cx, |_, _| *fetches.lock().unwrap() > before)
        .await;
    harness.read(cx, |window, cx| click_in(window, "page", "지금 받기", cx));
    harness
        .until(cx, |window, _| {
            label_of(window, "mail-sync-result").as_deref()
                == Some("이미 메일을 받고 있습니다. 잠시 뒤 다시 시도해 주세요.")
        })
        .await;
    running.abort();
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn search_finds_a_korean_subject_and_clearing_returns_to_the_folder(cx: &mut TestAppContext) {
    let (harness, _) = open(cx, naver(Login::Accept)).await;
    seed(&harness, true);
    go(&harness, cx, Page::Mail);
    harness
        .until(cx, |window, _| subjects(window).len() == 4)
        .await;
    harness.read(cx, |window, cx| {
        assert_eq!(
            window.find_by_label("메일 검색").placeholder(),
            Some("제목, 보낸 사람, 본문에서 검색 · 이 기기 안에서만 찾습니다")
        );
        click_in(window, "page", "메일 검색", cx);
        window.input("장학금", cx);
    });
    // The leading magnifier is the submit button, not decoration.
    harness.read(cx, |window, cx| {
        let submit = window.within("page").find_by_label("검색");
        click_on(window, &submit, cx);
    });
    harness
        .until(cx, |window, _| subjects(window) == [SCHOLARSHIP])
        .await;
    harness.read(cx, |window, _| {
        let heading = label_of(window, "mail-list-heading").unwrap();
        assert!(heading.starts_with("‘장학금’ 검색 결과"), "{heading}");
        assert_eq!(window.find_by_label("받은편지함").selected(), Some(false));
        // A single account: the result names its folder, not the service.
        let description = row(window, SCHOLARSHIP)
            .description()
            .unwrap_or_default()
            .to_owned();
        assert!(description.contains("받은편지함"), "{description}");
        assert!(!description.contains("네이버 메일"), "{description}");
        // The search submit and clear are icon buttons, named for readers.
        assert_eq!(
            window.within("page").find_by_label("검색").role(),
            Some(Role::Button)
        );
        assert_eq!(
            window.within("page").find_by_label("검색 지우기").role(),
            Some(Role::Button)
        );
    });
    harness.read(cx, |window, cx| {
        click_in(window, "page", "메일 검색", cx);
        window.input(" 없는말", cx);
    });
    harness.press(cx, "enter");
    harness
        .until(cx, |window, _| {
            label_of(window, "mail-empty-title").as_deref() == Some("검색 결과가 없습니다")
        })
        .await;
    // Several words that found nothing: every word must occur.
    harness.read(cx, |window, _| {
        assert_eq!(
            label_of(window, "mail-empty-text").as_deref(),
            Some("검색어가 모두 들어 있는 메일이 없습니다.")
        );
    });
    // One word: nothing more to say than the title.
    harness.read(cx, |window, cx| {
        click_in(window, "page", "메일 검색", cx);
        window.press("secondary-a", cx);
        window.input("없는말", cx);
    });
    harness.press(cx, "enter");
    harness
        .until(cx, |window, _| {
            label_of(window, "mail-empty-title").as_deref() == Some("검색 결과가 없습니다")
                && window.try_find("mail-empty-text").is_none()
        })
        .await;
    harness.read(cx, |window, cx| click(window, "검색 지우기", cx));
    harness
        .until(cx, |window, _| subjects(window).len() == 4)
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(window.find_by_label("받은편지함").selected(), Some(true));
        assert!(focused(window.find("mail-list-heading")));
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn search_results_say_which_account_and_folder_they_belong_to(cx: &mut TestAppContext) {
    let (harness, _) = open(cx, naver(Login::Accept)).await;
    seed(&harness, true);
    harness.core(async |app| {
        app.mail()
            .add_account("gmail", "me@gmail.com", "app-pw")
            .await
    });
    harness.core(async |app| app.mail().sync(None).await);
    go(&harness, cx, Page::Mail);
    harness
        .until(cx, |window, _| subjects(window).len() == 4)
        .await;
    // Two accounts: each address heads its folders.
    harness.read(cx, |window, _| {
        assert!(window.try_find_by_label(ADDRESS).is_some());
        assert!(window.try_find_by_label("me@gmail.com").is_some());
        // Outside a search a row names no folder or service.
        let description = row(window, SCHOLARSHIP)
            .description()
            .unwrap_or_default()
            .to_owned();
        assert!(!description.contains("네이버 메일"), "{description}");
        assert!(!description.contains("받은편지함"), "{description}");
    });
    harness.read(cx, |window, cx| {
        click_in(window, "page", "메일 검색", cx);
        window.input("장학금", cx);
    });
    harness.press(cx, "enter");
    harness
        .until(cx, |window, _| {
            subjects(window) == [SCHOLARSHIP, SCHOLARSHIP]
        })
        .await;
    harness.read(cx, |window, _| {
        // Both accounts' results are listed; the row says which one.
        let descriptions: Vec<String> = rows(window)
            .iter()
            .filter_map(|row| row.description().map(str::to_owned))
            .collect();
        assert_eq!(descriptions.len(), 2);
        assert!(
            descriptions
                .iter()
                .any(|description| description.contains("네이버 메일 · 받은편지함")),
            "{descriptions:?}"
        );
        assert!(
            descriptions
                .iter()
                .any(|description| description.contains("Gmail · 받은편지함")),
            "{descriptions:?}"
        );
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn a_long_recipient_list_expands_in_place_in_the_reader(cx: &mut TestAppContext) {
    const MANY: &str = "단체 메일";
    const OTHER: &str = "다른 단체 메일";
    const TO: &str = "\"Doe, John\" <john@example.com>, B <b@example.com>, C <c@example.com>, D <d@example.com>, E <e@example.com>";
    let script = naver(Login::Accept);
    script.mailboxes.set(
        "INBOX",
        Mailbox {
            uid_validity: 1,
            messages: vec![
                Message::new(1, today(), plain_to(MANY, TO, "본문")),
                Message::new(2, today(), plain_to(OTHER, TO, "다른 본문")),
            ],
        },
    );
    let (harness, _) = open(cx, script).await;
    seed(&harness, true);
    go(&harness, cx, Page::Mail);
    harness
        .until(cx, |window, _| subjects(window).len() == 2)
        .await;
    harness.read(cx, |window, cx| {
        let target = row(window, MANY);
        click_on(window, &target, cx);
    });
    harness
        .until(cx, |window, _| {
            label_of(window, "mail-subject").as_deref() == Some(MANY)
        })
        .await;
    harness.read(cx, |window, _| {
        // The stored name is shown as stored, without the header's quotes,
        // yet its comma does not split it into two recipients.
        let to = label_of(window, "mail-to").unwrap();
        assert!(to.contains("Doe, John <john@example.com>"), "{to}");
        assert!(to.contains("C <c@example.com>"), "{to}");
        assert!(
            !to.contains("D <d@example.com>"),
            "three recipients and a count: {to}"
        );
        assert!(window
            .try_find_by_label("받는 사람 외 2명 더 보기")
            .is_some());
    });
    harness.read(cx, |window, cx| {
        click(window, "받는 사람 외 2명 더 보기", cx);
    });
    harness.settle_motion(cx);
    harness.read(cx, |window, _| {
        let to = label_of(window, "mail-to").unwrap();
        assert!(to.contains("D <d@example.com>"), "{to}");
        assert!(to.contains("E <e@example.com>"), "{to}");
        assert!(window.try_find_by_label("받는 사람 접기").is_some());
    });
    // Moving to the next message shows its 받는 사람 collapsed again.
    let next = harness.read(cx, |window, _| {
        window
            .try_find("mail-next")
            .is_some_and(|button| button.disabled() != Some(true))
    });
    harness.read(cx, |window, cx| {
        click(
            window,
            if next {
                "다음 메일"
            } else {
                "이전 메일"
            },
            cx,
        );
    });
    harness
        .until(cx, |window, _| {
            label_of(window, "mail-subject").as_deref() == Some(OTHER)
        })
        .await;
    harness.read(cx, |window, _| {
        let to = label_of(window, "mail-to").unwrap();
        assert!(!to.contains("D <d@example.com>"), "{to}");
        assert!(window
            .try_find_by_label("받는 사람 외 2명 더 보기")
            .is_some());
        assert!(window.try_find_by_label("받는 사람 접기").is_none());
    });
    harness.read(cx, |window, cx| {
        click(window, "받는 사람 외 2명 더 보기", cx)
    });
    harness.settle_motion(cx);
    harness.read(cx, |window, cx| click(window, "받는 사람 접기", cx));
    harness.settle_motion(cx);
    harness.read(cx, |window, _| {
        let to = label_of(window, "mail-to").unwrap();
        assert!(!to.contains("D <d@example.com>"), "{to}");
        assert!(window
            .try_find_by_label("받는 사람 외 2명 더 보기")
            .is_some());
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn cc_shows_in_the_reader_with_its_own_expansion_and_resets(cx: &mut TestAppContext) {
    const MANY: &str = "참조가 많은 메일";
    const OTHER: &str = "참조 없는 메일";
    const TO: &str = "A <a@example.com>, B <b@example.com>, C <c@example.com>, D <d@example.com>";
    const CC: &str = "E <e@example.com>, F <f@example.com>, G <g@example.com>, H <h@example.com>, I <i@example.com>";
    let script = naver(Login::Accept);
    let day = today();
    script.mailboxes.set(
        "INBOX",
        Mailbox {
            uid_validity: 1,
            messages: vec![
                Message::new(1, day, plain_to_cc(MANY, TO, CC, "본문")),
                Message::new(
                    2,
                    day - jiff::Span::new().days(1),
                    plain_to(OTHER, ADDRESS, "다른 본문"),
                ),
            ],
        },
    );
    let (harness, _) = open(cx, script).await;
    seed(&harness, true);
    go(&harness, cx, Page::Mail);
    harness
        .until(cx, |window, _| subjects(window).len() == 2)
        .await;
    harness.read(cx, |window, cx| {
        let target = row(window, MANY);
        click_on(window, &target, cx);
    });
    harness
        .until(cx, |window, _| {
            label_of(window, "mail-subject").as_deref() == Some(MANY)
        })
        .await;
    harness.read(cx, |window, _| {
        let to = label_of(window, "mail-to").unwrap();
        assert!(to.contains("C <c@example.com>"), "{to}");
        assert!(!to.contains("D <d@example.com>"), "{to}");
        assert!(window
            .try_find_by_label("받는 사람 외 1명 더 보기")
            .is_some());
        let cc = label_of(window, "mail-cc").unwrap();
        assert!(cc.starts_with("참조 "), "{cc}");
        assert!(cc.contains("G <g@example.com>"), "{cc}");
        assert!(!cc.contains("H <h@example.com>"), "{cc}");
        assert!(window.try_find_by_label("참조 외 2명 더 보기").is_some());
    });
    // Expanding 참조 leaves 받는 사람 collapsed.
    harness.read(cx, |window, cx| {
        click(window, "참조 외 2명 더 보기", cx);
    });
    harness.settle_motion(cx);
    harness.read(cx, |window, _| {
        let to = label_of(window, "mail-to").unwrap();
        assert!(!to.contains("D <d@example.com>"), "{to}");
        assert!(window
            .try_find_by_label("받는 사람 외 1명 더 보기")
            .is_some());
        let cc = label_of(window, "mail-cc").unwrap();
        assert!(cc.contains("H <h@example.com>"), "{cc}");
        assert!(cc.contains("I <i@example.com>"), "{cc}");
        assert!(window.try_find_by_label("참조 접기").is_some());
    });
    // Expanding 받는 사람 keeps 참조 expanded, then both fold where they began.
    harness.read(cx, |window, cx| {
        click(window, "받는 사람 외 1명 더 보기", cx);
    });
    harness.settle_motion(cx);
    harness.read(cx, |window, _| {
        let to = label_of(window, "mail-to").unwrap();
        assert!(to.contains("D <d@example.com>"), "{to}");
        assert!(label_of(window, "mail-cc")
            .unwrap()
            .contains("I <i@example.com>"));
        assert!(window.try_find_by_label("받는 사람 접기").is_some());
        assert!(window.try_find_by_label("참조 접기").is_some());
    });
    // Another message has no 참조 line at all.
    harness.read(cx, |window, cx| click(window, "다음 메일", cx));
    harness
        .until(cx, |window, _| {
            label_of(window, "mail-subject").as_deref() == Some(OTHER)
        })
        .await;
    harness.read(cx, |window, _| {
        assert!(label_of(window, "mail-cc").is_none());
        assert!(window.try_find_by_label("참조 외 2명 더 보기").is_none());
        assert!(window
            .try_find_by_label("받는 사람 외 1명 더 보기")
            .is_none());
    });
    // Returning starts this message collapsed again.
    harness.read(cx, |window, cx| click(window, "이전 메일", cx));
    harness
        .until(cx, |window, _| {
            label_of(window, "mail-subject").as_deref() == Some(MANY)
        })
        .await;
    harness.read(cx, |window, _| {
        assert!(
            label_of(window, "mail-cc")
                .unwrap()
                .contains("G <g@example.com>")
                && !label_of(window, "mail-cc")
                    .unwrap()
                    .contains("H <h@example.com>")
        );
        assert!(window.try_find_by_label("참조 외 2명 더 보기").is_some());
        assert!(window
            .try_find_by_label("받는 사람 외 1명 더 보기")
            .is_some());
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn without_accounts_the_page_points_to_its_settings(cx: &mut TestAppContext) {
    let (harness, _) = open(cx, naver(Login::Accept)).await;
    harness.read(cx, |window, cx| open_page(window, "메일", cx));
    harness
        .until(cx, |window, _| {
            label_of(window, "mail-empty-title").as_deref() == Some("추가한 메일 계정이 없습니다")
        })
        .await;
    harness.read(cx, |window, cx| click(window, "메일 설정 열기", cx));
    harness
        .until(cx, |window, _| shown(window, "메일 계정 추가"))
        .await;
    harness.read(cx, |window, _| {
        assert!(focused(window.find("settings-pane-title")));
        assert_eq!(
            label_of(window, "settings-pane-title").as_deref(),
            Some("메일")
        );
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn the_keyboard_goes_from_folder_to_list_to_reader_and_back(cx: &mut TestAppContext) {
    let (harness, _) = open(cx, naver(Login::Accept)).await;
    seed(&harness, true);
    go(&harness, cx, Page::Mail);
    harness
        .until(cx, |window, _| subjects(window).len() == 4)
        .await;
    let listed = harness.read(cx, |window, cx| {
        let listed = subjects(window);
        click(window, "받은편지함", cx);
        listed
    });
    let (first, second) = (listed[0].clone(), listed[1].clone());
    harness
        .until(cx, |window, _| subjects(window) == listed)
        .await;
    harness
        .until(cx, |window, _| focused(window.find_by_label("받은편지함")))
        .await;
    harness.press(cx, "down");
    harness
        .until(cx, |window, _| focused(window.find_by_label("보낸편지함")))
        .await;
    harness.press(cx, "up");
    harness.press(cx, "right");
    harness
        .until(cx, |window, _| focused(row(window, &first)))
        .await;
    harness.press(cx, "down");
    harness
        .until(cx, |window, _| focused(row(window, &second)))
        .await;
    harness.press(cx, "enter");
    harness
        .until(cx, |window, _| {
            window.try_find("mail-subject").is_some_and(|subject| {
                subject.focused() == Some(true) && subject.label() == Some(second.as_str())
            })
        })
        .await;
    harness.press(cx, "escape");
    harness
        .until(cx, |window, _| {
            window.try_find("mail-subject").is_none() && focused(row(window, &second))
        })
        .await;
    harness.press(cx, "left");
    harness
        .until(cx, |window, _| focused(window.find_by_label("받은편지함")))
        .await;
    harness.finish(cx).await;
}

/// ⌘[ (Ctrl+[) leaves the open message like Escape (#742 B7).
#[gpui_kit::test]
async fn command_bracket_closes_the_open_message(cx: &mut TestAppContext) {
    let (harness, _) = open(cx, naver(Login::Accept)).await;
    seed(&harness, true);
    go(&harness, cx, Page::Mail);
    harness
        .until(cx, |window, _| subjects(window).len() == 4)
        .await;
    let first = harness.read(cx, |window, _| subjects(window)[0].clone());
    harness.read(cx, |window, cx| {
        let target = row(window, &first);
        click_on(window, &target, cx);
    });
    harness
        .until(cx, |window, _| window.try_find("mail-subject").is_some())
        .await;
    harness.press(cx, "secondary-[");
    harness
        .until(cx, |window, _| {
            window.try_find("mail-subject").is_none() && focused(row(window, &first))
        })
        .await;
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn a_sync_under_the_reader_shows_its_rows_after_escape(cx: &mut TestAppContext) {
    let script = naver(Login::Accept);
    let (harness, _) = open(cx, script.clone()).await;
    seed(&harness, true);
    go(&harness, cx, Page::Mail);
    harness
        .until(cx, |window, _| subjects(window).len() == 4)
        .await;
    harness.read(cx, |window, cx| {
        let row = row(window, SCHOLARSHIP);
        click_on(window, &row, cx);
    });
    harness
        .until(cx, |window, _| window.try_find("mail-subject").is_some())
        .await;
    const NEW: &str = "새로 온 공지";
    script.mailboxes.change("INBOX", |inbox| {
        inbox.messages.push(Message::new(
            8,
            today(),
            plain(NEW, "n@naver.com", "새 메일"),
        ));
    });
    harness.read(cx, |window, cx| click_in(window, "page", "지금 받기", cx));
    harness
        .until(cx, |window, _| {
            label_of(window, "mail-sync-result").as_deref() == Some("새 메일 1통")
        })
        .await;
    // Focus is on 새로고침, outside the reader: Escape still leaves it.
    harness.press(cx, "escape");
    harness
        .until(cx, |window, _| {
            window.try_find("mail-subject").is_none()
                && subjects(window).len() == 5
                && subjects(window).iter().any(|subject| subject == NEW)
        })
        .await;
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn a_search_at_its_limit_says_older_matches_are_left_out(cx: &mut TestAppContext) {
    let (harness, _) = open(cx, naver(Login::Accept)).await;
    seed(&harness, true);
    go(&harness, cx, Page::Mail);
    harness
        .until(cx, |window, _| subjects(window).len() == 4)
        .await;
    // Two of the inbox's subjects hold 학; the limit is lowered to two.
    let view = harness.view.upgrade().expect("the main window is open");
    cx.update(|cx| {
        let page = view.read(cx).mail_page_for_test().expect("the page shows");
        page.update(cx, |page, _| page.set_search_limit_for_test(2));
    });
    drop(view);
    harness.read(cx, |window, cx| {
        click_in(window, "page", "메일 검색", cx);
        window.input("학", cx);
    });
    harness.press(cx, "enter");
    harness
        .until(cx, |window, _| {
            window.try_find("mail-search-capped").is_some() && subjects(window).len() == 2
        })
        .await;
    harness.read(cx, |window, _| {
        let heading = label_of(window, "mail-list-heading").unwrap();
        assert!(heading.ends_with(", 2통 이상"), "{heading}");
        assert_eq!(
            label_of(window, "mail-search-capped").as_deref(),
            Some("최근 2통만 보여 줍니다. 검색어를 더 자세히 입력해 주세요.")
        );
    });
    harness.finish(cx).await;
}

/// Puts one more message into the scripted inbox.
fn arrives(script: &Script, uid: u32, subject: &str) {
    script.mailboxes.change("INBOX", |inbox| {
        inbox.messages.push(Message::new(
            uid,
            today(),
            plain(subject, "n@naver.com", "새 메일"),
        ));
    });
}

#[gpui_kit::test]
async fn a_sync_the_page_did_not_start_shows_on_the_open_page(cx: &mut TestAppContext) {
    let script = naver(Login::Accept);
    let (harness, _) = open(cx, script.clone()).await;
    seed(&harness, true);
    go(&harness, cx, Page::Mail);
    harness
        .until(cx, |window, _| subjects(window).len() == 4)
        .await;
    const NEW: &str = "자동으로 받은 메일";
    arrives(&script, 8, NEW);
    // As the automatic sync does: through core, not the page.
    harness.core(async |app| app.mail().sync(None).await);
    harness
        .until(cx, |window, _| {
            subjects(window).first().map(String::as_str) == Some(NEW)
        })
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(subjects(window).len(), 5);
        assert_eq!(
            window
                .within("mail-folders")
                .find_by_label("받은편지함")
                .selected(),
            Some(true)
        );
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn a_new_mail_click_on_the_open_page_shows_the_inbox_again(cx: &mut TestAppContext) {
    let script = naver(Login::Accept);
    let (harness, _) = open(cx, script.clone()).await;
    seed(&harness, true);
    go(&harness, cx, Page::Mail);
    harness
        .until(cx, |window, _| subjects(window).len() == 4)
        .await;
    harness.read(cx, |window, cx| click(window, "보낸편지함", cx));
    harness
        .until(cx, |window, _| subjects(window) == [SENT])
        .await;
    const NEW: &str = "알림으로 온 메일";
    arrives(&script, 8, NEW);
    harness.core(async |app| app.mail().sync(None).await);
    harness.app.mail().click_notification_for_test();
    harness
        .until(cx, |window, _| {
            window
                .within("mail-folders")
                .find_by_label("받은편지함")
                .selected()
                == Some(true)
                && subjects(window).len() == 5
                && subjects(window).iter().any(|subject| subject == NEW)
        })
        .await;
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn leaving_and_returning_keeps_the_folder_and_the_open_message(cx: &mut TestAppContext) {
    let (harness, _) = open(cx, naver(Login::Accept)).await;
    seed(&harness, true);
    go(&harness, cx, Page::Mail);
    harness
        .until(cx, |window, _| subjects(window).len() == 4)
        .await;
    harness.read(cx, |window, cx| click(window, "보낸편지함", cx));
    harness
        .until(cx, |window, _| subjects(window) == [SENT])
        .await;
    harness.read(cx, |window, cx| {
        let sent = row(window, SENT);
        click_on(window, &sent, cx);
    });
    harness
        .until(cx, |window, _| {
            label_of(window, "mail-subject").as_deref() == Some(SENT)
        })
        .await;
    go(&harness, cx, Page::Today);
    harness
        .until(cx, |window, _| title(window).as_deref() == Some("오늘"))
        .await;
    go(&harness, cx, Page::Mail);
    harness
        .until(cx, |window, _| {
            label_of(window, "mail-subject").as_deref() == Some(SENT)
        })
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(
            window
                .within("mail-folders")
                .find_by_label("보낸편지함")
                .selected(),
            Some(true)
        );
    });
    harness.read(cx, |window, cx| click(window, "목록으로 돌아가기", cx));
    harness
        .until(cx, |window, _| subjects(window) == [SENT])
        .await;
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn the_toolbar_says_when_mail_was_fetched_and_a_result_folds_away(cx: &mut TestAppContext) {
    let (harness, _) = open(cx, naver(Login::Accept)).await;
    seed(&harness, false);
    go(&harness, cx, Page::Mail);
    harness
        .until(cx, |window, _| {
            label_of(window, "mail-empty-title").as_deref() == Some("아직 받은 메일이 없습니다")
        })
        .await;
    harness.read(cx, |window, _| {
        // Nothing fetched yet.
        assert!(window.try_find("mail-fetched").is_none());
    });
    harness.read(cx, |window, cx| click_in(window, "page", "지금 받기", cx));
    // The notice shows at once; the last-fetched line follows the accounts'
    // reread after it (#781).
    harness
        .until(cx, |window, _| {
            label_of(window, "mail-sync-result").as_deref() == Some("새 메일 5통")
                && label_of(window, "mail-fetched").is_some()
        })
        .await;
    harness.read(cx, |window, _| {
        // Today's sync: the time alone, as `HH:MM` or 오전/오후 h:mm.
        let fetched = label_of(window, "mail-fetched").expect("the last-fetched line");
        assert!(fetched.starts_with("마지막 확인 "), "{fetched}");
        assert!(!fetched.contains('월'), "{fetched}");
        assert!(fetched.contains(':'), "{fetched}");
    });
    cx.executor().advance_clock(Duration::from_secs(6));
    harness.settle_motion(cx);
    harness
        .until(cx, |window, _| {
            window.try_find("mail-sync-result").is_none()
        })
        .await;
    harness.read(cx, |window, _| {
        assert!(window.try_find("mail-fetched").is_some());
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn an_empty_folder_offers_the_fetch_action_and_says_which_empty_it_is(
    cx: &mut TestAppContext,
) {
    // A synced folder the account holds nothing in, beside the inbox and
    // the sent folder.
    let mut script = naver(Login::Accept);
    script.folders.push(entry("\\Archive", "Archive"));
    script.mailboxes.set(
        "Archive",
        Mailbox {
            uid_validity: 1,
            messages: Vec::new(),
        },
    );
    let (harness, _) = open(cx, script).await;
    seed(&harness, false);
    go(&harness, cx, Page::Mail);
    harness
        .until(cx, |window, _| {
            label_of(window, "mail-empty-title").as_deref() == Some("아직 받은 메일이 없습니다")
        })
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(
            label_of(window, "mail-empty-text").as_deref(),
            Some("지금 받기를 누르면 최근 90일의 메일을 이 기기로 가져옵니다.")
        );
        // One account: no address heading, and the folder column no longer
        // repeats what the empty state says.
        assert!(window.try_find_by_label(ADDRESS).is_none());
        assert!(window
            .try_find_by_label("아직 받은 메일함이 없습니다. 지금 받기를 눌러 주세요.")
            .is_none());
        // The empty state's button says it fetches mail, apart from the
        // toolbar's 지금 받기.
        assert_eq!(
            label_of(window, "mail-empty-refresh").as_deref(),
            Some("메일 지금 받기")
        );
        assert_eq!(
            window
                .try_find("mail-empty-refresh")
                .and_then(|node| node.role()),
            Some(Role::Button)
        );
        assert_eq!(
            window.within("page").find_by_label("지금 받기").role(),
            Some(Role::Button)
        );
    });
    // The empty state's primary action is the toolbar's sync.
    harness.read(cx, |window, cx| window.click("mail-empty-refresh", cx));
    harness
        .until(cx, |window, _| subjects(window).len() == 4)
        .await;
    harness.settle_motion(cx);
    // 보낸편지함's message is unread on the server, yet its row shows no
    // count; 받은편지함 keeps its three.
    harness.read(cx, |window, _| {
        assert_eq!(
            window
                .within("mail-folders")
                .find_by_label("보낸편지함")
                .description(),
            None
        );
        assert_eq!(
            window
                .within("mail-folders")
                .find_by_label("받은편지함")
                .description(),
            Some("현재 페이지, 읽지 않은 메일 3통")
        );
    });
    // A folder that synced and holds nothing says it is empty, with the
    // action still at hand.
    harness.read(cx, |window, cx| click(window, "보관 편지함", cx));
    harness
        .until(cx, |window, _| {
            label_of(window, "mail-empty-title").as_deref() == Some("이 메일함은 비어 있습니다")
        })
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(
            label_of(window, "mail-empty-text").as_deref(),
            Some("최근 90일 동안 받은 메일만 이 기기에 둡니다.")
        );
        assert!(window.try_find("mail-empty-refresh").is_some());
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn the_list_and_the_reader_show_the_same_time(cx: &mut TestAppContext) {
    let (harness, _) = open(cx, naver(Login::Accept)).await;
    seed(&harness, true);
    go(&harness, cx, Page::Mail);
    harness
        .until(cx, |window, _| subjects(window).len() == 4)
        .await;
    // The report was sent the day before at 10:00 and received today at
    // 09:30 (the fake server's INTERNALDATE).
    let listed = harness.read(cx, |window, cx| {
        let report = row(window, REPORT);
        let description = report.description().unwrap_or_default().to_owned();
        click_on(window, &report, cx);
        description
            .split(" · ")
            .nth(1)
            .expect("the row's time")
            .to_owned()
    });
    harness
        .until(cx, |window, _| window.try_find("mail-date").is_some())
        .await;
    harness.read(cx, |window, _| {
        let date = label_of(window, "mail-date").unwrap();
        assert!(date.ends_with(&listed), "{date} vs {listed}");
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn an_account_that_syncs_again_loses_its_error(cx: &mut TestAppContext) {
    // Logins are refused while `refuse` is set.
    let refuse = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let connector = {
        let refuse = refuse.clone();
        Connector::scripted(move |_| {
            let script = naver(if refuse.load(Ordering::SeqCst) {
                Login::No("[AUTHENTICATIONFAILED] Invalid credentials".into())
            } else {
                Login::Accept
            });
            Box::pin(async move { Ok(script.spawn(Commands::default())) })
        })
    };
    let harness = Harness::open(
        cx,
        Start {
            extensions: &[extensions::EMAIL],
            network: Some(network(connector)),
            ..Start::default()
        },
    )
    .await;
    seed(&harness, true);
    go(&harness, cx, Page::Mail);
    harness
        .until(cx, |window, _| subjects(window).len() == 4)
        .await;
    refuse.store(true, Ordering::SeqCst);
    harness.read(cx, |window, cx| click_in(window, "page", "지금 받기", cx));
    harness
        .until(cx, |window, _| {
            window
                .try_find(("mail-sync-error", 0usize))
                .and_then(|node| node.label().map(str::to_owned))
                .is_some_and(|error| error.starts_with(&format!("{ADDRESS}: ")))
        })
        .await;
    // A failed account's line leads to the pane that can fix it.
    harness.read(cx, |window, _| {
        assert_eq!(
            window
                .try_find("mail-sync-settings")
                .and_then(|node| node.role()),
            Some(Role::Button)
        );
        assert!(shown(window, "메일 설정 열기"));
    });
    harness.settle_motion(cx);
    harness.read(cx, |window, cx| click(window, "메일 설정 열기", cx));
    harness
        .until(cx, |window, _| {
            shown(window, &format!("{ADDRESS} 연결 확인"))
        })
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(
            label_of(window, "settings-pane-title").as_deref(),
            Some("메일")
        );
        assert!(focused(window.find("settings-pane-title")));
    });
    go(&harness, cx, Page::Mail);
    // The automatic sync, say, gets through.
    refuse.store(false, Ordering::SeqCst);
    harness.core(async |app| app.mail().sync(None).await);
    harness
        .until(cx, |window, _| {
            window.try_find(("mail-sync-error", 0usize)).is_none()
        })
        .await;
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn a_reread_of_a_folder_shown_in_full_keeps_more_hidden(cx: &mut TestAppContext) {
    let script = naver(Login::Accept);
    let day = today();
    script.mailboxes.set(
        "INBOX",
        Mailbox {
            uid_validity: 1,
            messages: (1..=53)
                .map(|uid| {
                    Message::new(
                        uid,
                        day,
                        plain(&format!("메일 {uid}"), "a@naver.com", "본문"),
                    )
                })
                .collect(),
        },
    );
    let (harness, _) = open(cx, script).await;
    seed(&harness, true);
    go(&harness, cx, Page::Mail);
    harness
        .until(cx, |window, _| subjects(window).len() == 50)
        .await;
    harness.read(cx, |window, cx| click_in(window, "page", "더 보기", cx));
    harness
        .until(cx, |window, _| {
            subjects(window).len() == 53 && window.try_find("mail-more").is_none()
        })
        .await;
    // A sync with nothing new still ends, and the window's poll reads the
    // rows again: for four seconds of polls, 더 보기 stays away.
    harness.core(async |app| app.mail().sync(None).await);
    for _ in 0..400 {
        cx.run_until_parked();
        harness.read(cx, |window, _| {
            assert_eq!(subjects(window).len(), 53);
            assert!(window.try_find("mail-more").is_none());
        });
        cx.executor().advance_clock(Duration::from_millis(10));
        std::thread::sleep(Duration::from_millis(10));
    }
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn rows_a_sync_stores_show_before_it_ends(cx: &mut TestAppContext) {
    let script = naver(Login::Accept);
    let (harness, _) = open(cx, script.clone()).await;
    seed(&harness, true);
    go(&harness, cx, Page::Mail);
    harness
        .until(cx, |window, _| subjects(window).len() == 4)
        .await;
    // The inbox's new mail is stored, then the sync sticks in 보낸편지함,
    // so no account records its end.
    const NEW: &str = "먼저 저장된 메일";
    arrives(&script, 8, NEW);
    script.mailboxes.change("Sent Messages", |sent| {
        let mut stuck = Message::new(9, today(), plain("멈춘 메일", ADDRESS, "..."));
        stuck.stall = true;
        sent.messages.push(stuck);
    });
    let app = harness.app.clone();
    let _running = harness
        .runtime
        .spawn(async move { app.mail().sync(None).await });
    harness
        .until(cx, |window, _| {
            subjects(window).iter().any(|subject| subject == NEW)
        })
        .await;
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn both_readers_go_back_through_the_same_button(cx: &mut TestAppContext) {
    const NOTICE: &str = "겨울 계절학기 등록 안내";
    let (connector, _) = naver(Login::Accept).connector();
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Inbox,
            extensions: &[extensions::NOTICES, extensions::EMAIL],
            notices: &[NOTICE],
            network: Some(network(connector)),
            ..Start::default()
        },
    )
    .await;
    let back = |window: &mut Window, id: &'static str| {
        let back = window.find(id);
        (back.role(), back.label().map(str::to_owned))
    };
    harness
        .until(cx, |window, _| row_titles(window) == [NOTICE])
        .await;
    harness.settle_motion(cx);
    harness.read(cx, |window, cx| {
        let target = row(window, NOTICE);
        click_on(window, &target, cx);
    });
    harness
        .until(cx, |window, _| window.try_find("reader-back").is_some())
        .await;
    harness.settle_motion(cx);
    let notice = harness.read(cx, |window, _| back(window, "reader-back"));

    seed(&harness, true);
    go(&harness, cx, Page::Mail);
    harness
        .until(cx, |window, _| subjects(window).len() == 4)
        .await;
    harness.settle_motion(cx);
    harness.read(cx, |window, cx| {
        let report = row(window, REPORT);
        click_on(window, &report, cx);
    });
    harness
        .until(cx, |window, _| window.try_find("mail-back").is_some())
        .await;
    harness.settle_motion(cx);
    let mail = harness.read(cx, |window, _| back(window, "mail-back"));

    assert_eq!(
        notice,
        (Some(Role::Button), Some(crate::states::BACK.to_owned()))
    );
    assert_eq!(mail, notice);
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn reader_loads_one_more_mail_page_and_handles_an_empty_tail(cx: &mut TestAppContext) {
    for count in [50, 51] {
        let script = naver(Login::Accept);
        let day = today();
        script.mailboxes.set(
            "INBOX",
            Mailbox {
                uid_validity: 1,
                messages: (1..=count)
                    .map(|uid| {
                        Message::new(
                            uid,
                            day,
                            plain(&format!("메일 {uid}"), "a@naver.com", "본문"),
                        )
                    })
                    .collect(),
            },
        );
        let (harness, _) = open(cx, script).await;
        seed(&harness, true);
        go(&harness, cx, Page::Mail);
        harness
            .until(cx, |window, _| subjects(window).len() == 50)
            .await;
        let last = harness.read(cx, |window, _| subjects(window)[49].clone());
        harness.read(cx, |window, cx| {
            window.scroll(
                "page",
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(
                    gpui_kit::px(0.),
                    gpui_kit::px(-9000.),
                )),
                cx,
            );
        });
        harness.read(cx, |window, cx| {
            let target = row(window, &last);
            click_on(window, &target, cx);
        });
        harness
            .until(cx, |window, _| {
                window
                    .try_find("mail-next")
                    .is_some_and(|button| button.disabled() != Some(true))
            })
            .await;
        harness.read(cx, |window, cx| window.click("mail-next", cx));
        if count == 51 {
            harness
                .until(cx, |window, _| {
                    window
                        .try_find("mail-subject")
                        .is_some_and(|node| node.label() != Some(last.as_str()))
                })
                .await;
        } else {
            harness
                .until(cx, |window, _| {
                    window
                        .try_find("mail-next")
                        .is_some_and(|button| button.disabled() == Some(true))
                })
                .await;
            harness.read(cx, |window, _| {
                assert_eq!(window.find("mail-subject").label(), Some(last.as_str()))
            });
        }
        harness.finish(cx).await;
    }
}

#[gpui_kit::test]
async fn reader_follows_the_mail_list_and_returns_to_the_last_row(cx: &mut TestAppContext) {
    let (harness, _) = open(cx, naver(Login::Accept)).await;
    seed(&harness, true);
    go(&harness, cx, Page::Mail);
    harness
        .until(cx, |window, _| subjects(window).len() == 4)
        .await;
    let order = harness.read(cx, |window, _| subjects(window));
    harness.read(cx, |window, cx| {
        let target = row(window, &order[0]);
        click_on(window, &target, cx);
    });
    harness
        .until(cx, |window, _| {
            window
                .try_find("mail-next")
                .is_some_and(|button| button.disabled() != Some(true))
        })
        .await;
    harness.read(cx, |window, cx| window.click("mail-next", cx));
    harness
        .until(cx, |window, _| {
            window
                .try_find("mail-subject")
                .is_some_and(|node| node.label() == Some(order[1].as_str()))
        })
        .await;
    harness.press(cx, "escape");
    harness
        .until(cx, |window, _| {
            window.try_find("mail-subject").is_none() && focused(row(window, &order[1]))
        })
        .await;
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn adding_an_account_fetches_its_mail_right_away(cx: &mut TestAppContext) {
    let calls = Arc::new(AtomicUsize::new(0));
    let block = Arc::new(tokio::sync::Semaphore::new(0));
    let commands = Commands::default();
    let connector = {
        let (calls, block, commands) = (calls.clone(), block.clone(), commands.clone());
        Connector::scripted(move |_| {
            // The first connection is the add's login and LIST; the next is
            // its first sync, which the test holds until it has seen the row.
            let sync = calls.fetch_add(1, Ordering::SeqCst) > 0;
            let script = naver(Login::Accept);
            let (block, commands) = (block.clone(), commands.clone());
            Box::pin(async move {
                if sync {
                    let _permit = block.acquire().await.ok();
                }
                Ok(script.spawn(commands))
            })
        })
    };
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Settings(Pane::Mail),
            extensions: &[extensions::EMAIL],
            network: Some(network(connector)),
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| shown(window, "메일 계정 추가"))
        .await;
    harness.read(cx, |window, cx| {
        click_in(window, "page", "메일 주소", cx);
        window.input(ADDRESS, cx);
        click_in(window, "page", "앱 비밀번호", cx);
        window.input("app-pw", cx);
    });
    harness
        .until(cx, |window, _| enabled(window, "메일 계정 추가"))
        .await;
    harness.read(cx, |window, cx| {
        click_in(window, "page", "메일 계정 추가", cx)
    });
    // The account is saved and announced before its first sync finishes.
    harness
        .until(cx, |window, _| {
            shown(window, ADDED) && detail_shown(window, "메일 받는 중…")
        })
        .await;
    let remove = format!("{ADDRESS} 계정 삭제");
    harness.read(cx, |window, _| {
        assert!(shown(window, &format!("{ADDRESS} 계정 삭제")));
        assert!(!shown(window, &format!("{ADDRESS} 연결 확인")));
        assert!(!enabled(window, &remove), "busy while the first sync runs");
    });
    // Nothing has arrived until the sync's connection answers.
    let before = harness.core(async |app| {
        let accounts = app.mail().accounts().await?;
        let inbox = accounts[0]
            .folders
            .iter()
            .find(|folder| folder.name == "INBOX")
            .unwrap();
        let messages = app.mail().messages(inbox.id, None, 10).await?;
        Ok::<_, String>(messages.len())
    });
    assert_eq!(before, 0);
    block.add_permits(1);
    harness
        .until(cx, |window, _| {
            detail_shown(window, "마지막 확인") && !detail_shown(window, "메일 받는 중…")
        })
        .await;
    let stored = harness.core(async |app| {
        let accounts = app.mail().accounts().await?;
        assert!(accounts[0].synced_at.is_some());
        let inbox = accounts[0]
            .folders
            .iter()
            .find(|folder| folder.name == "INBOX")
            .unwrap();
        app.mail().messages(inbox.id, None, 10).await
    });
    assert_eq!(stored.len(), 4);
    harness.read(cx, |window, _| {
        assert!(enabled(window, &remove), "the account is usable again");
    });
    assert!(
        commands
            .verbs()
            .iter()
            .filter(|verb| *verb == "LOGIN")
            .count()
            >= 2,
        "the add logs in and the first sync opens its own session"
    );
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn a_failed_account_reenters_its_password_before_it_is_replaced(cx: &mut TestAppContext) {
    use std::sync::atomic::AtomicBool;
    let refuse = Arc::new(AtomicBool::new(false));
    let commands = Commands::default();
    let connector = {
        let (refuse, commands) = (refuse.clone(), commands.clone());
        Connector::scripted(move |_| {
            let script = naver(if refuse.load(Ordering::SeqCst) {
                Login::No("[AUTHENTICATIONFAILED] Invalid credentials".into())
            } else {
                Login::Accept
            });
            let commands = commands.clone();
            Box::pin(async move { Ok(script.spawn(commands)) })
        })
    };
    let harness = Harness::open(
        cx,
        Start {
            extensions: &[extensions::EMAIL],
            network: Some(network(connector)),
            ..Start::default()
        },
    )
    .await;
    // Add the account and fail its check so the pane offers the fix.
    harness.core(async |app| {
        let account = app.mail().add_account("naver", ADDRESS, "old-pw").await?;
        refuse.store(true, Ordering::SeqCst);
        let _ = app.mail().check_account(account.id).await;
        Ok::<(), String>(())
    });
    refuse.store(false, Ordering::SeqCst);
    go(&harness, cx, Page::Settings(Pane::Mail));
    let reenter = format!("{ADDRESS} 비밀번호 다시 입력");
    let check = format!("{ADDRESS} 연결 확인");
    let field = format!("{ADDRESS} 앱 비밀번호");
    let save = format!("{ADDRESS} 비밀번호 저장");
    let cancel = format!("{ADDRESS} 비밀번호 다시 입력 취소");
    harness
        .until(cx, |window, _| {
            shown(window, &reenter) && shown(window, &check)
        })
        .await;
    // 취소 closes the form and returns focus to the button that opened it.
    harness.read(cx, |window, cx| click_in(window, "page", &reenter, cx));
    harness
        .until(cx, |window, _| {
            shown(window, &field) && focused(window.find_by_label(&field))
        })
        .await;
    harness.read(cx, |window, cx| click_in(window, "page", &cancel, cx));
    harness
        .until(cx, |window, _| {
            !shown(window, &field) && focused(window.find_by_label(&reenter))
        })
        .await;
    // A refused new password keeps the form open for another try.
    harness.read(cx, |window, cx| click_in(window, "page", &reenter, cx));
    harness
        .until(cx, |window, _| {
            shown(window, &field) && focused(window.find_by_label(&field))
        })
        .await;
    refuse.store(true, Ordering::SeqCst);
    harness.read(cx, |window, cx| {
        click_in(window, "page", &field, cx);
        window.input("wrong-pw", cx);
    });
    harness.until(cx, |window, _| enabled(window, &save)).await;
    harness.read(cx, |window, cx| click_in(window, "page", &save, cx));
    harness
        .until(cx, |window, _| window.try_find("mail-pane-error").is_some())
        .await;
    harness.read(cx, |window, _| {
        let error = label_of(window, "mail-pane-error").unwrap();
        assert!(
            error.starts_with("네이버 메일 주소나 앱 비밀번호가 맞지 않습니다."),
            "{error}"
        );
        assert!(!error.contains("wrong-pw"));
        assert!(shown(window, &field), "the form stays open");
    });
    let view = harness.view.clone();
    let empty = move |cx: &App| {
        let view = view.upgrade().expect("the main window is open");
        let pane = view.read(cx).mail_pane().expect("the pane is open").clone();
        pane.read(cx).reset_password_for_test(cx).is_empty()
    };
    assert!(harness.read(cx, |_, cx| empty(cx)));
    harness
        .until(cx, |window, _| focused(window.find_by_label(&field)))
        .await;
    // Enter saves a password the server accepts, and the account recovers.
    refuse.store(false, Ordering::SeqCst);
    harness.read(cx, |window, cx| window.input("new-pw", cx));
    harness.read(cx, |window, cx| window.simulate_next_frame(cx));
    cx.run_until_parked();
    harness.press(cx, "enter");
    harness
        .until(cx, |window, _| {
            shown(window, "메일 서버에 연결했습니다.") && !shown(window, &field)
        })
        .await;
    // The pane rereads the accounts after the save; wait for the refreshed
    // row before checking that the error controls are gone.
    harness
        .until(cx, |window, _| {
            !shown(window, &reenter) && !shown(window, &check)
        })
        .await;
    harness.read(cx, |window, _| {
        assert!(!shown(window, &reenter));
        assert!(!shown(window, &check));
        assert!(shown(window, &format!("{ADDRESS} 계정 삭제")));
        assert!(window.try_find("mail-pane-error").is_none());
    });
    harness
        .until(cx, |window, _| focused(window.find_by_label("계정")))
        .await;
    let listed = harness.core(async |app| app.mail().accounts().await);
    assert!(listed[0].last_error.is_none());
    // A check reads the password the re-entry stored.
    harness.core(async |app| app.mail().check_account(listed[0].id).await);
    assert!(!commands
        .all()
        .iter()
        .any(|command| command.contains("wrong-pw") || command.contains("new-pw")));
    harness.finish(cx).await;
}
