//! The AppImage this process runs from (#647), if any: the file to start at
//! login and to replace with an update, where `current_exe` names only the
//! executable inside its temporary mount.

use std::{ffi::OsString, fs, path::PathBuf};

pub(crate) fn running() -> Option<PathBuf> {
    from(
        std::env::var_os("APPIMAGE"),
        std::env::var_os("APPDIR"),
        std::env::current_exe().ok(),
    )
}

/// The runtime sets `APPIMAGE` to the image's absolute path and `APPDIR` to
/// its mount, which must hold the executable, so a variable inherited from
/// elsewhere never names a file to start or replace.
fn from(
    appimage: Option<OsString>,
    appdir: Option<OsString>,
    exe: Option<PathBuf>,
) -> Option<PathBuf> {
    let appimage = PathBuf::from(appimage?);
    let appdir = fs::canonicalize(appdir?).ok()?;
    let exe = fs::canonicalize(exe?).ok()?;
    if !appimage.is_absolute() || !exe.starts_with(&appdir) {
        return None;
    }
    let appimage = fs::canonicalize(appimage).ok()?;
    fs::metadata(&appimage)
        .is_ok_and(|metadata| metadata.is_file())
        .then_some(appimage)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn only_the_appimage_whose_mount_runs_this_executable_counts() {
        let dir = std::env::temp_dir().join(format!("rhythm-appimage-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let image = dir.join("Rhythm.AppImage");
        let mount = dir.join("mount");
        fs::create_dir_all(mount.join("usr/bin")).unwrap();
        fs::write(&image, b"image").unwrap();
        let exe = mount.join("usr/bin/rhythm");
        fs::write(&exe, b"").unwrap();
        let elsewhere = dir.join("rhythm");
        fs::write(&elsewhere, b"").unwrap();
        let os = |path: &Path| Some(path.as_os_str().to_os_string());

        let found = from(os(&image), os(&mount), Some(exe.clone()));
        // Not run from the mount, a relative or missing image, or a folder.
        let refused = [
            from(os(&image), os(&mount), Some(elsewhere)),
            from(None, os(&mount), Some(exe.clone())),
            from(os(&image), None, Some(exe.clone())),
            from(
                Some("Rhythm.AppImage".into()),
                os(&mount),
                Some(exe.clone()),
            ),
            from(os(&dir.join("missing")), os(&mount), Some(exe.clone())),
            from(os(&mount), os(&mount), Some(exe)),
        ];
        let expected = fs::canonicalize(&image).unwrap();
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(found, Some(expected));
        assert_eq!(refused, [None, None, None, None, None, None]);
    }
}
