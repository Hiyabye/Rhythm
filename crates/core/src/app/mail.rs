//! The `email` extension's accounts, sync and local reads (#586). Every
//! call but `remove_account` checks the extension in core. Network use
//! happens inside an explicit add, check or sync, and in the automatic sync
//! ([`run_loop`]), which runs only while `email` and `auto_sync` are both on.
use super::App;
use crate::{
    extensions::{off_message, require, EMAIL},
    job::Busy,
    mail::{
        credentials::Credentials,
        presets::{self, Preset, PRESETS},
        session::{Folder, ReadOnlySession},
        sync::{window_start, Account, Run, Stop, INTERVAL},
        Error,
    },
    operation_gate::{AdmissionGate, EXITING},
    storage::{
        mail::{MailAccount, MailCursor, MailFolder, MailMessage, MailMessageItem, MailRecent},
        with_store, SharedStore,
    },
};
use serde::Serialize;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

/// A page of a folder's messages holds at most this many.
pub const MAX_PAGE: u32 = 200;
/// A search returns at most this many messages.
pub const MAX_SEARCH: u32 = 200;

/// How a sync request ended.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SyncOutcome {
    /// Another sync (explicit or automatic) was running; this one did not
    /// start. Its result shows in the accounts when it ends.
    AlreadyRunning,
    Done {
        accounts: Vec<AccountSync>,
    },
}

/// One account's part of a finished sync.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AccountSync {
    pub account_id: i64,
    pub address: String,
    pub new_messages: usize,
    /// Rhythm's Korean message, also stored as the account's `last_error`.
    pub error: Option<String>,
}

const SYNCING: &str = "메일을 받는 중입니다. 끝난 뒤 다시 확인해 주세요.";
const NO_PASSWORD: &str = "저장된 비밀번호가 없습니다. 비밀번호를 다시 입력해 주세요.";
const STOPPED: &str = "메일 동기화를 멈췄습니다.";
const NOT_SAVED: &str = "받은 메일을 저장하지 못했습니다.";
pub(super) const MESSAGE_MISSING: &str = "메일을 찾을 수 없습니다.";

#[cfg(test)]
mod sync_tests;
#[cfg(test)]
mod tests;

pub struct Mail<'a>(pub(super) &'a App);

impl Mail<'_> {
    /// The services an account can be added for.
    pub async fn presets(&self) -> Result<&'static [Preset], String> {
        self.0.with_extension(EMAIL, |_| Ok(PRESETS)).await
    }

    pub async fn accounts(&self) -> Result<Vec<MailAccount>, String> {
        self.0.with_extension(EMAIL, |s| s.mail_accounts()).await
    }

    /// Logs in and lists the folders first; only when both work are the
    /// account row and its keychain item saved.
    pub async fn add_account(
        &self,
        preset: &str,
        address: &str,
        password: &str,
    ) -> Result<MailAccount, String> {
        let app = self.0;
        let _lease = app.operation_gate.shared().await?;
        self.on()?;
        let credentials = Credentials::new(presets::require(preset)?, address, password)?;
        let preset = credentials.preset;
        let _changes = app.mail.changes.lock().await;
        if with_store(&app.store, |s| {
            s.mail_account_exists(preset.id, &credentials.address)
        })? {
            return Err("이미 추가한 메일 계정입니다.".into());
        }
        let folders = self
            .list_folders(preset, &credentials.address, &credentials.password)
            .await
            .map_err(|error| error.message(preset))?;
        app.mail.vault.save(&credentials)?;
        // The extension may have turned off while the server answered.
        let added = with_store(&app.store, |s| {
            require(s, EMAIL)?;
            s.mail_add_account(preset.id, &credentials.address, &folders)
        });
        if added.is_err() {
            let _ = app.mail.vault.clear(&credentials.address);
        }
        added
    }

    /// Deletes the keychain item, then the account with its folders and
    /// messages. Local only, and never refused while the extension is off:
    /// removing a credential always works (like `Cybercampus::forget_login`).
    pub async fn remove_account(&self, id: i64) -> Result<(), String> {
        let app = self.0;
        let _lease = app.operation_gate.shared().await?;
        let _changes = app.mail.changes.lock().await;
        let account = self.account(id)?;
        app.mail.vault.clear(&account.address)?;
        with_store(&app.store, |s| s.mail_remove_account(id)).map(|_| ())
    }

    /// Logs in and lists the folders again. A failure is also recorded as
    /// the account's `last_error`. Refused while a sync runs.
    pub async fn check_account(&self, id: i64) -> Result<MailAccount, String> {
        let app = self.0;
        let _lease = app.operation_gate.shared().await?;
        self.on()?;
        // A check takes the sync's slot: no second IMAP session runs, and the
        // folders are never replaced under a running sync.
        let _running = match app.mail.sync.begin() {
            Ok(running) => running,
            Err(_) => return Err(SYNCING.into()),
        };
        let account = self.account(id)?;
        let preset = presets::require(&account.preset)?;
        let Some(password) = app.mail.vault.load(&account.address)? else {
            with_store(&app.store, |s| {
                require(s, EMAIL)?;
                s.mail_record_error(id, NO_PASSWORD)
            })?;
            return Err(NO_PASSWORD.into());
        };
        let checked = self.list_folders(preset, &account.address, &password).await;
        with_store(&app.store, |s| {
            require(s, EMAIL)?;
            match &checked {
                Ok(folders) => s.mail_record_check(id, folders),
                Err(error) => s.mail_record_error(id, &error.message(preset)),
            }
        })?;
        checked.map_err(|error| error.message(preset))?;
        self.account(id)
    }

    /// Logs in and lists the folders with a new password before replacing
    /// the stored one (비밀번호 다시 입력). A refused login keeps the old
    /// password and is recorded as the account's `last_error`; a success
    /// stores the new password and clears the error. Refused while a sync
    /// runs, like [`Self::check_account`].
    pub async fn set_password(&self, id: i64, password: &str) -> Result<MailAccount, String> {
        let app = self.0;
        let _lease = app.operation_gate.shared().await?;
        self.on()?;
        // The same slot as a check: no second session and no password
        // change under a sync that is already logging in with the old one.
        let _running = match app.mail.sync.begin() {
            Ok(running) => running,
            Err(_) => return Err(SYNCING.into()),
        };
        let _changes = app.mail.changes.lock().await;
        let account = self.account(id)?;
        let preset = presets::require(&account.preset)?;
        let credentials = Credentials::new(preset, &account.address, password)?;
        let checked = self
            .list_folders(preset, &credentials.address, &credentials.password)
            .await;
        match &checked {
            Ok(folders) => {
                // The extension may have turned off while the server answered.
                with_store(&app.store, |s| {
                    require(s, EMAIL)?;
                    Ok(())
                })?;
                app.mail.vault.save(&credentials)?;
                with_store(&app.store, |s| {
                    require(s, EMAIL)?;
                    s.mail_record_check(id, folders)
                })?;
                self.account(id)
            }
            Err(error) => {
                with_store(&app.store, |s| {
                    require(s, EMAIL)?;
                    s.mail_record_error(id, &error.message(preset))
                })?;
                Err(error.message(preset))
            }
        }
    }

    /// Syncs one account, or every account with `None`: the last 90 days of
    /// each synced folder. One sync runs at a time; a request while another
    /// (explicit or automatic) runs returns [`SyncOutcome::AlreadyRunning`]
    /// instead of waiting. One account's failure is recorded and the next
    /// one still syncs.
    pub async fn sync(&self, account: Option<i64>) -> Result<SyncOutcome, String> {
        let app = self.0;
        let _lease = app.operation_gate.shared().await?;
        self.on()?;
        if app.maintenance_shutdown.load(Ordering::Acquire) {
            return Err(EXITING.into());
        }
        if let Some(id) = account {
            self.account(id)?;
        }
        sync_accounts(
            &app.mail,
            &app.store,
            &app.maintenance_shutdown,
            account,
            false,
        )
        .await
    }

    /// The first sync of an account that was just added: waits for a sync
    /// already running (explicit or automatic) to end instead of returning
    /// [`SyncOutcome::AlreadyRunning`], then syncs that account alone.
    pub async fn sync_new_account(&self, id: i64) -> Result<SyncOutcome, String> {
        let app = self.0;
        self.on()?;
        self.account(id)?;
        loop {
            app.mail.sync.wait().await;
            match self.sync(Some(id)).await? {
                SyncOutcome::AlreadyRunning => continue,
                outcome => return Ok(outcome),
            }
        }
    }

    /// An account's folders with their counts.
    pub async fn folders(&self, account_id: i64) -> Result<Vec<MailFolder>, String> {
        self.0
            .with_extension(EMAIL, |s| {
                s.mail_account(account_id)?
                    .map(|account| account.folders)
                    .ok_or_else(|| "메일 계정을 찾을 수 없습니다.".into())
            })
            .await
    }

    /// A folder's messages, newest first: at most `limit` (1 to
    /// [`MAX_PAGE`]) after `before` (the previous page's last row, which
    /// may have been deleted since), or the newest.
    pub async fn messages(
        &self,
        folder_id: i64,
        before: Option<MailCursor>,
        limit: u32,
    ) -> Result<Vec<MailMessageItem>, String> {
        let limit = page_limit(limit, MAX_PAGE)?;
        self.0
            .with_extension(EMAIL, |s| {
                s.mail_messages(folder_id, before.as_ref(), limit)
            })
            .await
    }

    /// One stored message in full; reading it changes nothing, here or on
    /// the server. The reader records a local open separately
    /// ([`Self::mark_opened`]).
    pub async fn message(&self, id: i64) -> Result<MailMessage, String> {
        self.0
            .with_extension(EMAIL, |s| s.mail_message(id))
            .await?
            .ok_or_else(|| MESSAGE_MISSING.into())
    }

    /// Records that the person opened this message in Rhythm: a local read
    /// state only, never sent to the server. Syncs keep it, the folder's
    /// unread count stays the server's number, and listing rows and new-mail
    /// notifications treat an opened message as read.
    pub async fn mark_opened(&self, id: i64) -> Result<(), String> {
        self.0
            .with_extension(EMAIL, |s| s.mail_mark_opened(id))
            .await
    }

    /// Stored messages whose subject, sender or text holds every term of
    /// `query`, newest first, at most `limit` (1 to [`MAX_SEARCH`]). Mail
    /// only: 검색 never sees it, and this never sees notices.
    pub async fn search(&self, query: &str, limit: u32) -> Result<Vec<MailMessageItem>, String> {
        let limit = page_limit(limit, MAX_SEARCH)?;
        self.0
            .with_extension(EMAIL, |s| s.mail_search(query, limit))
            .await
    }

    /// The newest stored messages across every account, with where each is,
    /// and how many are stored in all: the agent CLI's list.
    pub async fn recent(&self, limit: u32) -> Result<(Vec<MailRecent>, u64), String> {
        let limit = page_limit(limit, MAX_PAGE)?;
        self.0
            .with_extension(EMAIL, |s| {
                Ok((s.mail_recent(limit)?, s.mail_message_count()?))
            })
            .await
    }

    pub async fn auto_sync(&self) -> Result<bool, String> {
        self.0.with_extension(EMAIL, |s| s.mail_auto_sync()).await
    }

    /// Turns the automatic sync every 15 minutes on or off; the loop starts
    /// or stops (cancelling an automatic sync in progress) before this
    /// returns. The first automatic sync comes 15 minutes after it starts.
    pub async fn set_auto_sync(&self, enabled: bool) -> Result<(), String> {
        let app = self.0;
        app.with_extension(EMAIL, |s| s.mail_set_auto_sync(enabled))
            .await?;
        app.settle_loops().await;
        Ok(())
    }

    /// The 새 메일 알림 switch (#723): a count-only notification for new
    /// unread INBOX mail that the automatic sync found (default off).
    pub async fn notify(&self) -> Result<bool, String> {
        self.0.with_extension(EMAIL, |s| s.mail_notify()).await
    }

    /// Turning it off drops the mail waiting to be announced and every
    /// click token.
    pub async fn set_notify(&self, enabled: bool) -> Result<(), String> {
        self.0
            .with_extension(EMAIL, |s| s.mail_set_notify(enabled))
            .await
    }

    /// One-shot fallback for a new-mail click that arrived before the UI
    /// subscribed to [`Event::MailClicked`](crate::shell::Event): `true`
    /// while `email` is still on.
    pub async fn notification_activation(&self) -> Result<bool, String> {
        let app = self.0;
        let _lease = app.operation_gate.shared().await?;
        with_store(&app.store, |s| {
            let clicked = app.proactive.take_mail_activation();
            Ok(clicked && s.enabled(EMAIL)?)
        })
    }

    /// Records the pending activation and sends the event as an OS click would.
    #[cfg(any(test, feature = "test-support"))]
    pub fn click_notification_for_test(&self) {
        self.0.proactive.set_mail_activation();
        self.0.ui.emit(crate::shell::Event::MailClicked);
    }

    /// Connects, logs in, lists the folders and logs out.
    async fn list_folders(
        &self,
        preset: &'static Preset,
        address: &str,
        password: &str,
    ) -> Result<Vec<Folder>, Error> {
        let stream = self.0.mail.connector.connect(preset).await?;
        let mut session = ReadOnlySession::login(stream, address, password).await?;
        let folders = session.folders().await?;
        // The folders are what was asked; a failed goodbye changes nothing.
        let _ = session.logout().await;
        Ok(folders)
    }

    fn account(&self, id: i64) -> Result<MailAccount, String> {
        with_store(&self.0.store, |s| s.mail_account(id))?
            .ok_or_else(|| "메일 계정을 찾을 수 없습니다.".into())
    }

    fn on(&self) -> Result<(), String> {
        with_store(&self.0.store, |s| require(s, EMAIL))
    }
}

fn page_limit(limit: u32, max: u32) -> Result<u32, String> {
    if (1..=max).contains(&limit) {
        Ok(limit)
    } else {
        Err(format!("한 번에 1개부터 {max}개까지 볼 수 있습니다."))
    }
}

/// The sync shared by [`Mail::sync`] and [`run_loop`]; the caller holds a
/// shared operation lease. Only the `automatic` one queues new mail for a
/// notification (#723).
async fn sync_accounts(
    mail: &crate::mail::Mail,
    store: &SharedStore,
    shutdown: &AtomicBool,
    only: Option<i64>,
    automatic: bool,
) -> Result<SyncOutcome, String> {
    let running = match mail.sync.begin() {
        Ok(running) => running,
        Err(Busy::Running) => return Ok(SyncOutcome::AlreadyRunning),
        Err(Busy::Unavailable) => return Err("메일 동기화 상태를 확인하지 못했습니다.".into()),
    };
    // A disable cancels under the Store lock, and only a sync that has
    // begun: checking before `begin` could let one start after the switch.
    // Exit sets its flag before it cancels the slot, so a sync that began
    // after that cancel sees the flag here (as `Feed::sync` does).
    let accounts = with_store(store, |s| {
        if shutdown.load(Ordering::Acquire) {
            return Err(EXITING.into());
        }
        require(s, EMAIL)?;
        s.mail_accounts()
    })?;
    let cancel = running.token();
    let run = Run {
        store,
        cancel,
        limits: mail.limits,
        since: window_start(jiff::ZonedDateTime::now().date()),
        automatic,
    };
    let mut results = Vec::new();
    for account in accounts {
        if only.is_some_and(|id| id != account.id) {
            continue;
        }
        let preset = presets::require(&account.preset)?;
        let (new_messages, error) = match mail.vault.load(&account.address) {
            Ok(Some(password)) => {
                let target = Account {
                    id: account.id,
                    preset,
                    address: &account.address,
                    password: &password,
                };
                match run.account(&mail.connector, &target).await {
                    Ok(count) => (count, None),
                    Err(Stop::Cancelled) => return Err(STOPPED.into()),
                    Err(Stop::Off(message)) => return Err(message),
                    Err(Stop::Mail(error)) => (0, Some(error.message(preset))),
                    Err(Stop::Store(error)) => {
                        eprintln!("Mail: {error}");
                        (0, Some(NOT_SAVED.to_owned()))
                    }
                }
            }
            Ok(None) => (0, Some(NO_PASSWORD.to_owned())),
            // The credential store's own Korean message.
            Err(error) => (0, Some(error)),
        };
        // Recorded under the same checks as every commit, so nothing is
        // written after the switch turned off.
        let recorded = with_store(store, |s| {
            if !s.enabled(EMAIL)? {
                return Err(off_message(EMAIL));
            }
            if cancel.is_cancelled() {
                return Err(STOPPED.into());
            }
            s.mail_record_sync(account.id, error.as_deref())
        });
        match recorded {
            Ok(()) => {}
            // Removed while it synced: nothing to record.
            Err(error) if error == crate::storage::mail::GONE => continue,
            Err(error) => return Err(error),
        }
        results.push(AccountSync {
            account_id: account.id,
            address: account.address,
            new_messages,
            error,
        });
    }
    Ok(SyncOutcome::Done { accounts: results })
}

/// The automatic sync (#586): every [`INTERVAL`] while `email` and
/// `auto_sync` are on (`App::match_loops` starts and stops it), the first
/// one an interval after it starts, never at once. Each sync holds a shared
/// lease, so maintenance finds none running; `stop` also abandons a sync in
/// progress, which commits nothing of its unfinished chunk.
pub(super) async fn run_loop(
    mail: Arc<crate::mail::Mail>,
    store: SharedStore,
    gate: Arc<AdmissionGate>,
    shutdown: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
) {
    let ending = || shutdown.load(Ordering::Acquire) || stop.load(Ordering::Acquire);
    loop {
        let woken = mail.wake.notified();
        tokio::pin!(woken);
        // Registered before the flags are read, so a stop signalled between
        // the read and the wait still ends this wait.
        woken.as_mut().enable();
        if ending() {
            return;
        }
        tokio::select! {
            _ = tokio::time::sleep(INTERVAL) => {}
            _ = &mut woken => continue,
        }
        let woken = mail.wake.notified();
        tokio::pin!(woken);
        woken.as_mut().enable();
        if ending() {
            return;
        }
        // A lease can wait behind maintenance, which may be waiting for
        // the caller of a stop; a stop must not wait for the lease.
        let lease = tokio::select! {
            lease = gate.shared() => lease,
            _ = &mut woken => continue,
        };
        let Ok(_lease) = lease else { continue };
        if ending() {
            return;
        }
        tokio::select! {
            result = sync_accounts(&mail, &store, &shutdown, None, true) => {
                if let Err(error) = result {
                    eprintln!("Mail: {error}");
                }
            }
            _ = crate::job::cancelled(&stop, std::time::Duration::from_millis(50)) => return,
        }
    }
}
