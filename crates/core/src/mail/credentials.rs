//! Mail passwords live only in the OS credential store (#586), like the eClass
//! login: never in SQLite, backups, errors, logs or debug output. One item
//! per account: service `<identifier>.mail`, account = the address.
use super::presets::Preset;
use std::{collections::HashMap, sync::Mutex};

/// A validated address and password for one preset.
#[derive(Clone, PartialEq, Eq)]
pub struct Credentials {
    pub preset: &'static Preset,
    /// The full address in lower case: the IMAP user name and the
    /// credential-store account.
    pub address: String,
    pub password: String,
}
impl std::fmt::Debug for Credentials {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Credentials")
            .field("preset", &self.preset.id)
            .field("address", &self.address)
            .finish_non_exhaustive()
    }
}
impl PartialEq for Preset {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}
impl Eq for Preset {}

impl Credentials {
    pub fn new(preset: &'static Preset, address: &str, password: &str) -> Result<Self, String> {
        let address = normalize_address(preset, address)?;
        // IMAP LOGIN sends the password as a quoted string, which carries
        // printable ASCII only; a control character could also end the
        // command early.
        if password.is_empty() || password.len() > 256 {
            return Err("비밀번호를 확인해 주세요.".into());
        }
        if !password.bytes().all(|b| (0x20..=0x7e).contains(&b)) {
            return Err("비밀번호에는 영문, 숫자, 기호와 공백만 쓸 수 있습니다.".into());
        }
        Ok(Self {
            preset,
            address,
            password: password.into(),
        })
    }
}

/// The address trimmed and in lower case, when it has a plain local part and
/// one of the preset's domains.
pub fn normalize_address(preset: &Preset, address: &str) -> Result<String, String> {
    let address = address.trim().to_ascii_lowercase();
    let valid = address.len() <= 254
        && address.split_once('@').is_some_and(|(local, domain)| {
            !local.is_empty()
                && local.len() <= 64
                && !local.starts_with('.')
                && !local.ends_with('.')
                && !local.contains("..")
                && local
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._+-".contains(&b))
                && preset.domains.contains(&domain)
        });
    if valid {
        Ok(address)
    } else {
        Err(format!(
            "{} 주소(@{})를 확인해 주세요.",
            preset.name,
            preset.domains.join(", @")
        ))
    }
}

/// The credential-store service of one bundle identifier. A validation build
/// has its own identifier and so its own entries, never the production ones.
pub fn service_name(identifier: &str) -> String {
    format!("{identifier}.mail")
}

enum Backend {
    Native(String),
    #[cfg(any(test, feature = "test-support"))]
    Memory(Mutex<HashMap<String, String>>),
}

/// The passwords of every mail account, keyed by address. Reads are cached
/// for the life of the process, like the eClass login, so the automatic sync
/// does not ask the OS credential store every 15 minutes; a save or clear
/// updates the cache.
pub struct Vault {
    backend: Backend,
    cached: Mutex<Cache>,
    #[cfg(any(test, feature = "test-support"))]
    reads: std::sync::atomic::AtomicUsize,
    /// Runs once after the next backend read, before its result is cached:
    /// a test puts a concurrent `clear` there.
    #[cfg(test)]
    after_read: Mutex<Option<AfterRead>>,
}

#[cfg(test)]
type AfterRead = Box<dyn FnOnce(&Vault) + Send>;

/// The cached passwords and a generation that every save, clear and forget
/// moves on, under the same lock: a load caches what it read only when no
/// save or clear happened since it began, so a slow read can never put back
/// a password that was removed while it ran.
#[derive(Default)]
struct Cache {
    entries: HashMap<String, Option<String>>,
    generation: u64,
}

impl Vault {
    fn with(backend: Backend) -> Self {
        Self {
            backend,
            cached: Mutex::default(),
            #[cfg(any(test, feature = "test-support"))]
            reads: Default::default(),
            #[cfg(test)]
            after_read: Mutex::default(),
        }
    }
    pub fn native(identifier: &str) -> Self {
        Self::with(Backend::Native(service_name(identifier)))
    }
    #[cfg(any(test, feature = "test-support"))]
    pub fn memory() -> Self {
        Self::with(Backend::Memory(Mutex::default()))
    }
    /// How many reads reached the backend, for tests of the cache.
    #[cfg(any(test, feature = "test-support"))]
    pub fn backend_reads(&self) -> usize {
        self.reads.load(std::sync::atomic::Ordering::Relaxed)
    }
    pub fn load(&self, address: &str) -> Result<Option<String>, String> {
        let began = match self.cached.lock() {
            Ok(cache) => {
                if let Some(cached) = cache.entries.get(address) {
                    return Ok(cached.clone());
                }
                Some(cache.generation)
            }
            Err(_) => None,
        };
        #[cfg(any(test, feature = "test-support"))]
        self.reads
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let loaded = match &self.backend {
            Backend::Native(service) => native_get(service, address),
            #[cfg(any(test, feature = "test-support"))]
            Backend::Memory(items) => Ok(items.lock().map_err(|_| LOCKED)?.get(address).cloned()),
        }?;
        #[cfg(test)]
        if let Some(hook) = self.after_read.lock().ok().and_then(|mut h| h.take()) {
            hook(self);
        }
        // Only a successful read is cached, and only when nothing changed
        // the entry meanwhile; an error is asked again.
        if let (Ok(mut cache), Some(began)) = (self.cached.lock(), began) {
            if cache.generation == began {
                cache.entries.insert(address.to_owned(), loaded.clone());
            }
        }
        Ok(loaded)
    }
    /// Records what a save or clear just wrote.
    fn remember(&self, address: &str, password: Option<String>) {
        if let Ok(mut cache) = self.cached.lock() {
            cache.generation += 1;
            cache.entries.insert(address.to_owned(), password);
        }
    }
    /// Forgets the cached entry, so the next load asks the backend.
    fn forget(&self, address: &str) {
        if let Ok(mut cache) = self.cached.lock() {
            cache.generation += 1;
            cache.entries.remove(address);
        }
    }
    pub fn save(&self, credentials: &Credentials) -> Result<(), String> {
        // A failed write leaves the store's state unknown: ask it next time.
        self.forget(&credentials.address);
        self.save_backend(credentials)?;
        self.remember(&credentials.address, Some(credentials.password.clone()));
        Ok(())
    }
    pub fn clear(&self, address: &str) -> Result<(), String> {
        self.forget(address);
        self.clear_backend(address)?;
        self.remember(address, None);
        Ok(())
    }
    fn save_backend(&self, credentials: &Credentials) -> Result<(), String> {
        match &self.backend {
            Backend::Native(service) => {
                native_set(service, &credentials.address, &credentials.password)
            }
            #[cfg(any(test, feature = "test-support"))]
            Backend::Memory(items) => {
                items
                    .lock()
                    .map_err(|_| LOCKED)?
                    .insert(credentials.address.clone(), credentials.password.clone());
                Ok(())
            }
        }
    }
    fn clear_backend(&self, address: &str) -> Result<(), String> {
        match &self.backend {
            Backend::Native(service) => native_clear(service, address),
            #[cfg(any(test, feature = "test-support"))]
            Backend::Memory(items) => {
                items.lock().map_err(|_| LOCKED)?.remove(address);
                Ok(())
            }
        }
    }
}
#[cfg(any(test, feature = "test-support"))]
const LOCKED: &str = "메일 비밀번호에 접근하지 못했습니다.";

#[cfg(any(target_os = "macos", windows, target_os = "linux"))]
fn entry(service: &str, address: &str) -> Result<keyring::Entry, String> {
    keyring::Entry::new(service, address)
        .map_err(|_| "운영체제 보안 저장소에 접근하지 못했습니다.".to_owned())
}
#[cfg(any(target_os = "macos", windows, target_os = "linux"))]
fn native_get(service: &str, address: &str) -> Result<Option<String>, String> {
    match entry(service, address)?.get_password() {
        Ok(value) if !value.is_empty() => Ok(Some(value)),
        Ok(_) | Err(keyring::Error::NoEntry) => Ok(None),
        Err(_) => Err("운영체제 보안 저장소에서 메일 비밀번호를 읽지 못했습니다.".into()),
    }
}
#[cfg(any(target_os = "macos", windows, target_os = "linux"))]
fn native_set(service: &str, address: &str, password: &str) -> Result<(), String> {
    entry(service, address)?
        .set_password(password)
        .map_err(|_| "메일 비밀번호를 운영체제 보안 저장소에 저장하지 못했습니다.".to_owned())
}
#[cfg(any(target_os = "macos", windows, target_os = "linux"))]
fn native_clear(service: &str, address: &str) -> Result<(), String> {
    match entry(service, address)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(_) => Err("메일 비밀번호를 운영체제 보안 저장소에서 삭제하지 못했습니다.".into()),
    }
}
#[cfg(not(any(target_os = "macos", windows, target_os = "linux")))]
fn native_get(_service: &str, _address: &str) -> Result<Option<String>, String> {
    Ok(None)
}
#[cfg(not(any(target_os = "macos", windows, target_os = "linux")))]
fn native_set(_service: &str, _address: &str, _password: &str) -> Result<(), String> {
    Err("이 운영체제에서는 메일 비밀번호를 저장할 수 없습니다.".into())
}
#[cfg(not(any(target_os = "macos", windows, target_os = "linux")))]
fn native_clear(_service: &str, _address: &str) -> Result<(), String> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mail::presets::find;

    #[test]
    fn each_identifier_has_its_own_service() {
        assert_eq!(
            service_name(crate::paths::IDENTIFIER),
            "io.github.hiyabye.rhythm.mail"
        );
        assert_eq!(
            service_name("io.github.hiyabye.rhythm.gpui.validation"),
            "io.github.hiyabye.rhythm.gpui.validation.mail"
        );
        // Never the eClass login's entry.
        assert_ne!(
            service_name(crate::paths::IDENTIFIER),
            crate::archive::cybercampus::credentials::service_name(crate::paths::IDENTIFIER)
        );
    }

    #[test]
    fn addresses_must_belong_to_their_preset() {
        let naver = find("naver").unwrap();
        let daum = find("daum").unwrap();
        let sogang = find("sogang").unwrap();
        let ok = |preset, address| Credentials::new(preset, address, "app-pass").map(|c| c.address);
        assert_eq!(
            ok(naver, "  Hong.Gil-Dong@Naver.com "),
            Ok("hong.gil-dong@naver.com".into())
        );
        assert_eq!(ok(daum, "kim@hanmail.net"), Ok("kim@hanmail.net".into()));
        assert_eq!(
            ok(sogang, "student@sogang.ac.kr"),
            Ok("student@sogang.ac.kr".into())
        );
        for (preset, address) in [
            (naver, "hong@gmail.com"),
            (naver, "hong"),
            (naver, "@naver.com"),
            (naver, "a@b@naver.com"),
            (naver, ".hong@naver.com"),
            (naver, "ho..ng@naver.com"),
            (naver, "홍길동@naver.com"),
            (naver, "hong@naver.com\r\nA1 DELETE INBOX"),
            (sogang, "student@mail.sogang.ac.kr"),
            (sogang, "student@sogang.ac.kr.evil.example"),
        ] {
            assert_eq!(
                ok(preset, address).map_err(|e| e.contains("주소")),
                Err(true),
                "{address}"
            );
        }
        let long = format!("{}@naver.com", "a".repeat(65));
        assert!(ok(naver, &long).is_err());
    }

    #[test]
    fn passwords_are_bounded_printable_ascii() {
        let gmail = find("gmail").unwrap();
        let with = |password: &str| Credentials::new(gmail, "me@gmail.com", password);
        assert!(with("abcd efgh ijkl mnop").is_ok());
        assert!(with("p\"a\\ss!").is_ok());
        assert!(with("").is_err());
        assert!(with(&"x".repeat(257)).is_err());
        assert!(with("pass\r\nA2 LOGOUT").is_err());
        assert!(with("비밀번호").is_err());
    }

    #[test]
    fn debug_output_never_shows_the_password() {
        let credentials =
            Credentials::new(find("daum").unwrap(), "me@daum.net", "secret-app-pw").unwrap();
        let shown = format!("{credentials:?}");
        assert!(shown.contains("me@daum.net") && shown.contains("daum"));
        assert!(!shown.contains("secret-app-pw"), "{shown}");
    }

    #[test]
    fn the_memory_vault_keeps_one_password_per_address() {
        let vault = Vault::memory();
        let gmail = find("gmail").unwrap();
        let first = Credentials::new(gmail, "one@gmail.com", "first-pw").unwrap();
        let second = Credentials::new(gmail, "two@gmail.com", "second-pw").unwrap();
        vault.save(&first).unwrap();
        vault.save(&second).unwrap();
        assert_eq!(
            vault.load("one@gmail.com").unwrap().as_deref(),
            Some("first-pw")
        );
        vault.clear("one@gmail.com").unwrap();
        assert_eq!(vault.load("one@gmail.com").unwrap(), None);
        assert_eq!(
            vault.load("two@gmail.com").unwrap().as_deref(),
            Some("second-pw")
        );
    }

    #[test]
    fn reads_are_cached_until_a_save_or_clear() {
        let vault = Vault::memory();
        let gmail = find("gmail").unwrap();
        vault
            .save(&Credentials::new(gmail, "me@gmail.com", "first-pw").unwrap())
            .unwrap();
        // The save filled the cache: no read reaches the backend.
        for _ in 0..3 {
            assert_eq!(
                vault.load("me@gmail.com").unwrap().as_deref(),
                Some("first-pw")
            );
        }
        assert_eq!(vault.backend_reads(), 0);
        assert_eq!(vault.load("other@gmail.com").unwrap(), None);
        assert_eq!(vault.load("other@gmail.com").unwrap(), None);
        assert_eq!(vault.backend_reads(), 1);
        // Removing the account must not leave the old password usable.
        vault.clear("me@gmail.com").unwrap();
        assert_eq!(vault.load("me@gmail.com").unwrap(), None);
        vault
            .save(&Credentials::new(gmail, "me@gmail.com", "second-pw").unwrap())
            .unwrap();
        assert_eq!(
            vault.load("me@gmail.com").unwrap().as_deref(),
            Some("second-pw")
        );
        assert_eq!(vault.backend_reads(), 1);
    }
}
