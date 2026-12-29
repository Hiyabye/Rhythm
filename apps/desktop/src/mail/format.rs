//! The 메일 page's and pane's wording: folder names, dates, sizes, row
//! names and the result of a sync.

use crate::clock::{self, ClockFormat};
use jiff::{civil::Date, tz::TimeZone};
use rhythm_core::{
    app::SyncOutcome,
    mail::{presets, session::Role},
    storage::mail::{MailAccount, MailFolder, MailMessageItem},
};

/// Shown for a message without a subject or a sender.
pub(crate) const NO_SUBJECT: &str = "(제목 없음)";
const NO_SENDER: &str = "(보낸 사람 없음)";

/// The folder's name in the folder column: the Korean name of a role the
/// sync reads, else the last level of the decoded name the server gave it
/// (`[Gmail]/중요` shows as 중요). Commands keep using the raw name.
pub(crate) fn folder_name(folder: &MailFolder) -> String {
    match folder.role {
        Some(Role::Inbox) => "받은편지함".into(),
        Some(Role::Sent) => "보낸편지함".into(),
        Some(Role::Archive) => "보관 편지함".into(),
        Some(Role::Flagged) => "중요 편지함".into(),
        _ => leaf(folder).into(),
    }
}

/// The decoded name after its last hierarchy delimiter. Modified UTF-7
/// encodes only non-ASCII text, so the delimiter (ASCII) sits at the same
/// places in the decoded name as in the raw one.
fn leaf(folder: &MailFolder) -> &str {
    let name = folder.display_name.as_str();
    folder
        .delimiter
        .as_deref()
        .filter(|delimiter| !delimiter.is_empty())
        .and_then(|delimiter| name.rsplit(delimiter).find(|part| !part.is_empty()))
        .unwrap_or(name)
}

/// The folders the column lists: those a sync fetches, the inbox first and
/// the others in the server's order.
pub(crate) fn listed(account: &MailAccount) -> Vec<&MailFolder> {
    let mut folders: Vec<&MailFolder> = account
        .folders
        .iter()
        .filter(|folder| folder.synced && folder.selectable)
        .collect();
    folders.sort_by_key(|folder| folder.role != Some(Role::Inbox));
    folders
}

/// The unread count the folder's row shows: the server's number, except
/// for 보낸편지함, where a message the person sent being unread means
/// nothing to them.
pub(crate) fn shown_unread(folder: &MailFolder) -> u32 {
    if folder.role == Some(Role::Sent) {
        0
    } else {
        folder.unread
    }
}

/// Where a search result lives, for the row's meta line: its folder and,
/// with two or more accounts, the account's service before it
/// (`Gmail · 보낸편지함`). `None` when the folder is no longer listed.
pub(crate) fn search_meta(accounts: &[MailAccount], item: &MailMessageItem) -> Option<String> {
    let account = accounts
        .iter()
        .find(|account| account.id == item.account_id)?;
    let folder = account
        .folders
        .iter()
        .find(|folder| folder.id == item.folder_id)?;
    let name = folder_name(folder);
    Some(if accounts.len() > 1 {
        format!("{} · {name}", service(&account.preset))
    } else {
        name
    })
}

/// How many recipients a collapsed 받는 사람 line shows.
pub(crate) const RECIPIENTS_SHOWN: usize = 3;

/// The recipients of a stored `to` list (`Name <address>` joined by ", ").
/// A comma inside a quoted name or angle brackets does not separate two,
/// and neither does one before the current entry has any address: an
/// unquoted `Doe, John <j@x>` is one recipient, as is a quoted name alone
/// (`"Doe, John", jane@x` is two).
pub(crate) fn recipients(to: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut quoted = false;
    let mut angle = false;
    let mut escaped = false;
    for (index, ch) in to.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' if quoted => escaped = true,
            '"' => quoted = !quoted,
            '<' if !quoted => angle = true,
            '>' if !quoted => angle = false,
            ',' if !quoted && !angle => {
                let current = to[start..index].trim();
                let closed_quote =
                    current.len() >= 2 && current.starts_with('"') && current.ends_with('"');
                if current.is_empty()
                    || current.contains('<')
                    || current.contains('@')
                    || closed_quote
                {
                    if !current.is_empty() {
                        out.push(current);
                    }
                    start = index + 1;
                }
            }
            _ => {}
        }
    }
    let last = to[start..].trim();
    if !last.is_empty() {
        out.push(last);
    }
    out
}

/// The 받는 사람 value when `expanded` is false: the first
/// [`RECIPIENTS_SHOWN`] recipients and how many were left out.
pub(crate) fn recipient_preview(to: &str, expanded: bool) -> (String, usize) {
    let all = recipients(to);
    if expanded || all.len() <= RECIPIENTS_SHOWN {
        return (all.join(", "), 0);
    }
    (
        all[..RECIPIENTS_SHOWN].join(", "),
        all.len() - RECIPIENTS_SHOWN,
    )
}

/// The folder a page opens on: the first account's inbox, else its first
/// listed folder.
pub(crate) fn first_folder(accounts: &[MailAccount]) -> Option<i64> {
    accounts
        .iter()
        .find_map(|account| listed(account).first().map(|folder| folder.id))
}

/// Whether folder `id` is an account's inbox.
pub(crate) fn is_inbox(accounts: &[MailAccount], id: i64) -> bool {
    accounts
        .iter()
        .flat_map(|account| &account.folders)
        .any(|folder| folder.id == id && folder.role == Some(Role::Inbox))
}

/// Where a new-mail click goes: the first listed inbox, else the folder a
/// page opens on.
pub(crate) fn first_inbox(accounts: &[MailAccount]) -> Option<i64> {
    accounts
        .iter()
        .flat_map(listed)
        .find(|folder| folder.role == Some(Role::Inbox))
        .map(|folder| folder.id)
        .or_else(|| first_folder(accounts))
}

/// The toolbar's last-fetched line: when the account synced longest ago
/// last fetched its mail, so everything listed is at least that fresh.
/// `None` until an account has synced.
pub(crate) fn fetched_line(accounts: &[MailAccount], clock: ClockFormat) -> Option<String> {
    // Core writes every `synced_at` in one UTC format, so the text order is
    // the time order.
    let oldest = accounts
        .iter()
        .filter_map(|account| account.synced_at.as_deref())
        .min()?;
    Some(fetched_in(
        oldest,
        clock,
        crate::clock::local_now().date(),
        &TimeZone::system(),
    ))
}

fn fetched_in(value: &str, format: ClockFormat, today: Date, zone: &TimeZone) -> String {
    let Some(local) = clock::local_time(value, zone) else {
        return format!("마지막 확인 {value}");
    };
    let time = clock::time(local.time(), false, format);
    if local.date() == today {
        format!("마지막 확인 {time}")
    } else if local.year() == today.year() {
        format!("마지막 확인 {}월 {}일 {time}", local.month(), local.day())
    } else {
        format!(
            "마지막 확인 {}년 {}월 {}일",
            local.year(),
            local.month(),
            local.day()
        )
    }
}

/// The service's Korean name.
pub(crate) fn service(preset: &str) -> &str {
    presets::find(preset).map_or(preset, |preset| preset.name)
}

/// A time in a list: the time alone today, the month and day this year,
/// the whole date before.
pub(crate) fn list_date(value: &str, clock: ClockFormat) -> String {
    list_date_in(
        value,
        clock,
        crate::clock::local_now().date(),
        &TimeZone::system(),
    )
}

fn list_date_in(value: &str, format: ClockFormat, today: Date, zone: &TimeZone) -> String {
    let Some(local) = clock::local_time(value, zone) else {
        return value.into();
    };
    if local.date() == today {
        clock::time(local.time(), false, format)
    } else if local.year() == today.year() {
        format!("{}월 {}일", local.month(), local.day())
    } else {
        format!("{}년 {}월 {}일", local.year(), local.month(), local.day())
    }
}

pub(crate) fn subject(item: &MailMessageItem) -> &str {
    if item.subject.trim().is_empty() {
        NO_SUBJECT
    } else {
        &item.subject
    }
}

/// The sender's name without the address, or the address alone.
pub(crate) fn sender(from: &str) -> &str {
    let from = from.trim();
    if from.is_empty() {
        return NO_SENDER;
    }
    match from.split_once(" <") {
        Some((name, _)) if !name.trim().is_empty() => name.trim().trim_matches('"'),
        _ => from.trim_start_matches('<').trim_end_matches('>'),
    }
}

/// Whether a row shows as read: the server's `\Seen` or opened in Rhythm.
pub(crate) fn read(item: &MailMessageItem) -> bool {
    item.seen || item.opened
}

/// A row's accessible name: the subject and the shown read state, as an
/// archive row says its own.
pub(crate) fn row_label(item: &MailMessageItem) -> String {
    let state = if read(item) {
        "읽음"
    } else {
        "읽지 않음"
    };
    format!("{} {state}", subject(item))
}

/// A row's description: sender, the search result's folder when there is
/// one, date and the marks the row shows.
pub(crate) fn row_description(
    item: &MailMessageItem,
    clock: ClockFormat,
    search_meta: Option<&str>,
) -> String {
    let mut parts = vec![sender(&item.from).to_owned()];
    if let Some(meta) = search_meta {
        parts.push(meta.to_owned());
    }
    parts.push(list_date(&item.received_at, clock));
    if item.has_attachments {
        parts.push("첨부 파일 있음".into());
    }
    if item.too_large {
        parts.push(HEADERS_ONLY_MARK.into());
    }
    parts.join(" · ")
}

/// The row mark of a message whose body was not stored. It names no reason:
/// a body over the size cap and one that timed out are stored the same way.
pub(crate) const HEADERS_ONLY_MARK: &str = "머리글만 저장";

/// The account row's state line: when it last synced, or that it has not.
pub(crate) fn synced_line(account: &MailAccount, clock: ClockFormat) -> String {
    let service = service(&account.preset);
    match &account.synced_at {
        Some(at) => format!(
            "{service} · 마지막 확인 {}",
            clock::archive_date(Some(at), Some(clock))
        ),
        None => format!("{service} · 아직 받지 않음"),
    }
}

/// What a finished 새로고침 says, and the accounts that failed, by id,
/// with their Korean errors.
pub(crate) fn sync_result(outcome: &SyncOutcome) -> (String, Vec<(i64, String)>) {
    match outcome {
        SyncOutcome::AlreadyRunning => (ALREADY_RUNNING.into(), Vec::new()),
        SyncOutcome::Done { accounts } => {
            let errors: Vec<(i64, String)> = accounts
                .iter()
                .filter_map(|account| {
                    let error = account.error.as_ref()?;
                    Some((account.account_id, format!("{}: {error}", account.address)))
                })
                .collect();
            let new: usize = accounts.iter().map(|account| account.new_messages).sum();
            let finished = accounts.iter().filter(|a| a.error.is_none()).count();
            let notice = match (finished, new) {
                (0, _) if !accounts.is_empty() => "메일을 받지 못했습니다.".into(),
                (_, 0) => "새 메일이 없습니다.".into(),
                (_, new) => format!("새 메일 {new}통"),
            };
            (notice, errors)
        }
    }
}

/// 새로고침 while another sync, explicit or automatic, already runs.
pub(crate) const ALREADY_RUNNING: &str = "이미 메일을 받고 있습니다. 잠시 뒤 다시 시도해 주세요.";

#[cfg(test)]
mod tests {
    use super::*;
    use rhythm_core::app::AccountSync;

    fn account_sync(address: &str, new: usize, error: Option<&str>) -> AccountSync {
        AccountSync {
            account_id: 1,
            address: address.into(),
            new_messages: new,
            error: error.map(Into::into),
        }
    }

    fn folder(role: Option<Role>, name: &str, synced: bool) -> MailFolder {
        MailFolder {
            id: 1,
            name: name.into(),
            display_name: name.into(),
            delimiter: Some("/".into()),
            role,
            selectable: true,
            synced,
            messages: 0,
            unread: 0,
        }
    }

    #[test]
    fn roles_have_korean_names_and_other_folders_keep_theirs() {
        assert_eq!(
            folder_name(&folder(Some(Role::Inbox), "INBOX", true)),
            "받은편지함"
        );
        assert_eq!(
            folder_name(&folder(Some(Role::Sent), "Sent", true)),
            "보낸편지함"
        );
        assert_eq!(
            folder_name(&folder(Some(Role::Archive), "A", true)),
            "보관 편지함"
        );
        assert_eq!(
            folder_name(&folder(Some(Role::Flagged), "F", true)),
            "중요 편지함"
        );
        assert_eq!(
            folder_name(&folder(None, "수업/자료구조", true)),
            "자료구조"
        );
        assert_eq!(folder_name(&folder(None, "Classes", true)), "Classes");
    }

    #[test]
    fn a_nested_folder_shows_its_last_level() {
        let mut important = folder(None, "[Gmail]/&yRHGlA-", true);
        important.display_name = "[Gmail]/중요".into();
        assert_eq!(folder_name(&important), "중요");
        // Another delimiter, and a trailing one.
        let mut dotted = folder(None, "INBOX.Lectures.CSE4100", true);
        dotted.display_name = dotted.name.clone();
        dotted.delimiter = Some(".".into());
        assert_eq!(folder_name(&dotted), "CSE4100");
        let mut trailing = folder(None, "수업/", true);
        trailing.display_name = trailing.name.clone();
        assert_eq!(folder_name(&trailing), "수업");
        // No delimiter: the whole name.
        let mut flat = folder(None, "a/b", true);
        flat.delimiter = None;
        assert_eq!(folder_name(&flat), "a/b");
        // The raw name stays what commands use.
        assert_eq!(important.name, "[Gmail]/&yRHGlA-");
    }

    #[test]
    fn only_synced_folders_are_listed_with_the_inbox_first() {
        let mut sent = folder(Some(Role::Sent), "Sent", true);
        sent.id = 2;
        let mut inbox = folder(Some(Role::Inbox), "INBOX", true);
        inbox.id = 3;
        let mut trash = folder(Some(Role::Trash), "Trash", false);
        trash.id = 4;
        let account = MailAccount {
            id: 1,
            preset: "naver".into(),
            address: "me@naver.com".into(),
            created_at: String::new(),
            checked_at: None,
            synced_at: None,
            last_error: None,
            folders: vec![sent, trash, inbox],
        };
        let ids: Vec<i64> = listed(&account).iter().map(|folder| folder.id).collect();
        assert_eq!(ids, [3, 2]);
        assert_eq!(first_folder(&[account]), Some(3));
        assert_eq!(first_folder(&[]), None);
    }

    #[test]
    fn list_dates_shorten_with_recency() {
        let seoul = TimeZone::fixed(jiff::tz::Offset::constant(9));
        let today = jiff::civil::date(2026, 12, 14);
        let at = |value| list_date_in(value, ClockFormat::Twelve, today, &seoul);
        assert_eq!(at("2026-12-14T00:30:00Z"), "오전 9:30");
        assert_eq!(at("2026-12-13T14:59:00Z"), "12월 13일");
        assert_eq!(at("2026-12-13T15:00:00Z"), "오전 12:00");
        assert_eq!(at("2026-11-02T03:00:00Z"), "11월 2일");
        assert_eq!(at("2025-12-31T03:00:00Z"), "2025년 12월 31일");
        assert_eq!(at("someday"), "someday");
    }

    #[test]
    fn the_last_fetched_line_shortens_with_recency() {
        let seoul = TimeZone::fixed(jiff::tz::Offset::constant(9));
        let today = jiff::civil::date(2026, 12, 14);
        let at = |value, clock| fetched_in(value, clock, today, &seoul);
        assert_eq!(
            at("2026-12-14T06:12:00.250Z", ClockFormat::Twelve),
            "마지막 확인 오후 3:12"
        );
        assert_eq!(
            at("2026-12-14T06:12:00Z", ClockFormat::TwentyFour),
            "마지막 확인 15:12"
        );
        assert_eq!(
            at("2026-12-13T03:00:00Z", ClockFormat::Twelve),
            "마지막 확인 12월 13일 오후 12:00"
        );
        assert_eq!(
            at("2025-12-31T03:00:00Z", ClockFormat::Twelve),
            "마지막 확인 2025년 12월 31일"
        );
    }

    #[test]
    fn the_last_fetched_line_follows_the_account_synced_longest_ago() {
        let account = |id, synced_at: Option<&str>| MailAccount {
            id,
            preset: "naver".into(),
            address: format!("{id}@naver.com"),
            created_at: String::new(),
            checked_at: None,
            synced_at: synced_at.map(Into::into),
            last_error: None,
            folders: Vec::new(),
        };
        assert_eq!(fetched_line(&[account(1, None)], ClockFormat::Twelve), None);
        let both = [
            account(1, Some("2025-12-31T03:00:00Z")),
            account(2, Some("2025-06-01T03:00:00Z")),
            account(3, None),
        ];
        let line = fetched_line(&both, ClockFormat::Twelve).unwrap();
        assert!(line.starts_with("마지막 확인 2025년 6월 1일"), "{line}");
    }

    #[test]
    fn senders_are_shown_by_name() {
        assert_eq!(sender("홍길동 <hong@sogang.ac.kr>"), "홍길동");
        assert_eq!(sender("\"Sogang\" <a@b.kr>"), "Sogang");
        assert_eq!(sender("<a@b.kr>"), "a@b.kr");
        assert_eq!(sender("a@b.kr"), "a@b.kr");
        assert_eq!(sender(" "), NO_SENDER);
    }

    fn account(id: i64, preset: &str, folders: Vec<MailFolder>) -> MailAccount {
        MailAccount {
            id,
            preset: preset.into(),
            address: format!("{id}@example.com"),
            created_at: String::new(),
            checked_at: None,
            synced_at: None,
            last_error: None,
            folders,
        }
    }

    fn item(account_id: i64, folder_id: i64) -> MailMessageItem {
        MailMessageItem {
            id: 1,
            account_id,
            folder_id,
            subject: "제목".into(),
            from: "보낸 사람 <a@b.kr>".into(),
            sent_at: None,
            received_at: "2026-12-14T00:30:00Z".into(),
            seen: false,
            opened: false,
            flagged: false,
            too_large: false,
            has_attachments: false,
            snippet: String::new(),
        }
    }

    #[test]
    fn the_sent_folder_hides_its_unread_count() {
        let mut sent = folder(Some(Role::Sent), "Sent", true);
        sent.unread = 2;
        assert_eq!(shown_unread(&sent), 0);
        let mut inbox = folder(Some(Role::Inbox), "INBOX", true);
        inbox.unread = 3;
        assert_eq!(shown_unread(&inbox), 3);
        let mut other = folder(None, "수업", true);
        other.unread = 1;
        assert_eq!(shown_unread(&other), 1);
    }

    #[test]
    fn a_message_opened_in_rhythm_reads_as_read_before_the_server_agrees() {
        let mut message = item(1, 10);
        assert_eq!(row_label(&message), "제목 읽지 않음");
        message.opened = true;
        assert_eq!(row_label(&message), "제목 읽음");
        assert!(!message.seen, "the server's flag stays as it was");
        let mut seen = item(1, 10);
        seen.seen = true;
        assert_eq!(row_label(&seen), "제목 읽음");
    }

    #[test]
    fn a_search_result_shows_its_folder_and_service_only_with_several_accounts() {
        let mut naver_inbox = folder(Some(Role::Inbox), "INBOX", true);
        naver_inbox.id = 10;
        let mut naver_sent = folder(Some(Role::Sent), "Sent", true);
        naver_sent.id = 11;
        let mut gmail_inbox = folder(Some(Role::Inbox), "INBOX", true);
        gmail_inbox.id = 20;
        let naver = account(1, "naver", vec![naver_inbox.clone(), naver_sent]);
        let gmail = account(2, "gmail", vec![gmail_inbox]);
        // One account: the folder alone.
        assert_eq!(
            search_meta(std::slice::from_ref(&naver), &item(1, 10)).as_deref(),
            Some("받은편지함")
        );
        // Several: the service before the folder, so two INBOX rows differ.
        let both = [naver, gmail];
        assert_eq!(
            search_meta(&both, &item(1, 10)).as_deref(),
            Some("네이버 메일 · 받은편지함")
        );
        assert_eq!(
            search_meta(&both, &item(2, 20)).as_deref(),
            Some("Gmail · 받은편지함")
        );
        // A message whose folder is gone has no meta to show.
        assert_eq!(search_meta(&both, &item(1, 99)), None);
    }

    #[test]
    fn recipients_split_on_commas_outside_names_and_addresses() {
        assert_eq!(
            recipients("me@sogang.ac.kr, Lee <lee@sogang.ac.kr>"),
            ["me@sogang.ac.kr", "Lee <lee@sogang.ac.kr>"]
        );
        assert_eq!(
            recipients("\"Doe, John\" <john@example.com>, Jane <jane@example.com>"),
            [
                "\"Doe, John\" <john@example.com>",
                "Jane <jane@example.com>"
            ]
        );
        // Mail stored before names with commas were quoted.
        assert_eq!(
            recipients("Doe, John <john@example.com>, Jane <jane@example.com>"),
            ["Doe, John <john@example.com>", "Jane <jane@example.com>"]
        );
        // A quoted name alone is a whole entry.
        assert_eq!(
            recipients("\"Doe, John\", jane@example.com"),
            ["\"Doe, John\"", "jane@example.com"]
        );
        assert_eq!(recipients(" a@b.kr ,  c@d.kr ,"), ["a@b.kr", "c@d.kr"]);
        assert_eq!(
            recipients(" \"A \\\"B\\\", C\" <c@x.kr>, d@x.kr"),
            vec!["\"A \\\"B\\\", C\" <c@x.kr>", "d@x.kr"]
        );
        assert!(recipients("  ").is_empty());
    }

    #[test]
    fn a_long_recipient_list_shows_three_and_counts_the_rest() {
        let to = "A <a@x.kr>, B <b@x.kr>, C <c@x.kr>, D <d@x.kr>, E <e@x.kr>";
        assert_eq!(
            recipient_preview(to, false),
            ("A <a@x.kr>, B <b@x.kr>, C <c@x.kr>".into(), 2)
        );
        assert_eq!(recipient_preview(to, true), (to.into(), 0));
        let short = "A <a@x.kr>, B <b@x.kr>";
        assert_eq!(recipient_preview(short, false), (short.into(), 0));
    }

    #[test]
    fn a_sync_says_what_came_and_which_accounts_failed() {
        assert_eq!(
            sync_result(&SyncOutcome::AlreadyRunning),
            (ALREADY_RUNNING.into(), vec![])
        );
        let done = |accounts| SyncOutcome::Done { accounts };
        assert_eq!(
            sync_result(&done(vec![account_sync("a@naver.com", 3, None)])).0,
            "새 메일 3통"
        );
        assert_eq!(
            sync_result(&done(vec![account_sync("a@naver.com", 0, None)])).0,
            "새 메일이 없습니다."
        );
        let (notice, errors) = sync_result(&done(vec![
            account_sync("a@naver.com", 2, None),
            account_sync("b@gmail.com", 0, Some("Gmail 서버에 연결하지 못했습니다.")),
        ]));
        assert_eq!(notice, "새 메일 2통");
        assert_eq!(
            errors,
            [(
                1,
                "b@gmail.com: Gmail 서버에 연결하지 못했습니다.".to_owned()
            )]
        );
        let (notice, errors) =
            sync_result(&done(vec![account_sync("b@gmail.com", 0, Some("실패"))]));
        assert_eq!(notice, "메일을 받지 못했습니다.");
        assert_eq!(errors.len(), 1);
    }
}
