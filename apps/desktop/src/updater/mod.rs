//! Install only packages authenticated by core. The UI owns the staged
//! package until shutdown, so a declined confirmation or failed install can retry.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(any(windows, test))]
mod windows;
#[cfg(windows)]
pub(crate) use windows::cleanup_staging;

use rhythm_core::app::{App, PackageKind, StagedUpdate, UpdateInfo};
use std::sync::Arc;

#[cfg(any(target_os = "macos", windows, test))]
const INSTALL_DIR_PREFIX: &str = ".rhythm-update-";

#[cfg(any(target_os = "macos", windows))]
use std::{
    io,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

pub(crate) struct Pending {
    pub(crate) info: UpdateInfo,
    kind: PackageKind,
    #[cfg(windows)]
    file_name: String,
    bytes: Vec<u8>,
}

impl From<StagedUpdate> for Pending {
    fn from(update: StagedUpdate) -> Self {
        let (info, kind, _file_name, bytes) = update.into_parts();
        Self {
            info,
            kind,
            #[cfg(windows)]
            file_name: _file_name,
            bytes,
        }
    }
}

pub(crate) async fn install_and_restart(
    app: Arc<App>,
    pending: Arc<Pending>,
) -> Result<(), String> {
    let guard = app.exclusive_maintenance().await?;
    guard.stop_ai_engine().await.map_err(|error| {
        format!("AI 엔진을 멈추지 못해 업데이트를 설치하지 않았습니다. {error}")
    })?;
    tokio::task::spawn_blocking(move || {
        pending.install()?;
        // Leave admission closed until the GPUI quit hook runs App::shutdown.
        guard.hold_until_exit();
        Ok(())
    })
    .await
    .map_err(|_| "업데이트 설치 작업을 마치지 못했습니다.".to_string())?
}

impl Pending {
    fn install(&self) -> Result<(), String> {
        match self.kind {
            #[cfg(target_os = "macos")]
            PackageKind::MacAppArchive => macos::install(&self.info.version, &self.bytes),
            #[cfg(windows)]
            PackageKind::WindowsNsis => windows::install(&self.file_name, &self.bytes),
            #[cfg(target_os = "linux")]
            PackageKind::LinuxAppImage => linux::install(&self.bytes),
            _ => Err("이 기기에 맞는 업데이트 파일이 아닙니다.".into()),
        }
    }
}

#[cfg(any(target_os = "macos", windows))]
struct InstallDir(PathBuf);

#[cfg(any(target_os = "macos", windows))]
impl InstallDir {
    fn new(parent: &Path) -> io::Result<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        for _ in 0..100 {
            let path = parent.join(format!(
                "{INSTALL_DIR_PREFIX}{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            #[cfg(target_os = "macos")]
            let result = {
                use std::os::unix::fs::DirBuilderExt as _;
                std::fs::DirBuilder::new().mode(0o700).create(&path)
            };
            #[cfg(windows)]
            let result = windows::create_private_dir(&path);
            match result {
                Ok(()) => return Ok(Self(path)),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        }
        Err(io::Error::from(io::ErrorKind::AlreadyExists))
    }

    fn keep(self) {
        std::mem::forget(self);
    }
}

#[cfg(any(target_os = "macos", windows))]
impl Drop for InstallDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
