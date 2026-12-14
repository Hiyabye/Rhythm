//! The `email` extension's accounts (#586). Every call but `remove_account`
//! checks the extension in core; network use happens only inside an explicit
//! add or check, never in the background.
use super::App;
use crate::{
    extensions::{require, EMAIL},
    mail::{
        credentials::Credentials,
        presets::{self, Preset, PRESETS},
        session::{Folder, ReadOnlySession},
        Error,
    },
    storage::{mail::MailAccount, with_store},
};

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
            .folders(preset, &credentials.address, &credentials.password)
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
    /// the account's `last_error`.
    pub async fn check_account(&self, id: i64) -> Result<MailAccount, String> {
        let app = self.0;
        let _lease = app.operation_gate.shared().await?;
        self.on()?;
        let account = self.account(id)?;
        let preset = presets::require(&account.preset)?;
        let Some(password) = app.mail.vault.load(&account.address)? else {
            let message = "저장된 비밀번호가 없습니다. 계정을 지우고 다시 추가해 주세요.";
            with_store(&app.store, |s| {
                require(s, EMAIL)?;
                s.mail_record_error(id, message)
            })?;
            return Err(message.into());
        };
        let checked = self.folders(preset, &account.address, &password).await;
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

    /// Connects, logs in, lists the folders and logs out.
    async fn folders(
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
