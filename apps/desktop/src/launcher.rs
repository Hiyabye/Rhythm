//! The app menu entry of an AppImage (#647). An AppImage installs nothing, so
//! every launch from one writes `<identifier>.desktop` and its icons into the
//! user's data folder: the app then shows in the desktop's app menu, and the
//! desktop names its windows and notifications by the entry (the windows'
//! `app_id` and `StartupWMClass` are the identifier). The entry starts the
//! image at its current path, so a moved image fixes it at its next launch.
//! A validation build writes its own entry, by its own identifier.

use std::{
    ffi::OsString,
    fs, io,
    path::{Path, PathBuf},
};

/// The icon sizes `scripts/bundle-linux.mjs` puts in the image.
const ICON_SIZES: [&str; 2] = ["256x256", "512x512"];

/// Writes the entry and its icons for the AppImage this process runs from,
/// when they differ from what is there; does nothing outside an AppImage.
pub(crate) fn install() {
    let Some(image) = crate::appimage::running() else {
        return;
    };
    // `running` checked that this mount holds the executable.
    let Some(mount) = std::env::var_os("APPDIR") else {
        return;
    };
    let result = data_home(std::env::var_os("XDG_DATA_HOME"), std::env::var_os("HOME"))
        .ok_or_else(|| "홈 폴더를 찾지 못했습니다.".to_string())
        .and_then(|data| install_in(&data, Path::new(&mount), &image));
    if let Err(error) = result {
        eprintln!("앱 메뉴 항목을 쓰지 못했습니다: {error}");
    }
}

/// `$XDG_DATA_HOME`, or `~/.local/share` when it is unset or relative (the
/// spec ignores a relative one).
fn data_home(xdg: Option<OsString>, home: Option<OsString>) -> Option<PathBuf> {
    match xdg.map(PathBuf::from) {
        Some(data) if data.is_absolute() => Some(data),
        _ => home.map(|home| Path::new(&home).join(".local/share")),
    }
}

/// The icons first, so the menu never shows the entry without its icon.
fn install_in(data: &Path, mount: &Path, image: &Path) -> Result<(), String> {
    let image = image.to_str().ok_or("AppImage 경로를 읽지 못했습니다.")?;
    let entry = desktop_entry(image)
        .ok_or("AppImage 경로에 앱 메뉴 항목에 쓸 수 없는 문자(%, 제어 문자)가 있습니다.")?;
    let icon = format!("{}.png", crate::IDENTIFIER);
    for size in ICON_SIZES {
        let apps = Path::new("icons/hicolor").join(size).join("apps");
        let bytes = fs::read(mount.join("usr/share").join(&apps).join(&icon))
            .map_err(|error| format!("{size} 아이콘: {error}"))?;
        replace(&data.join(&apps).join(&icon), &bytes).map_err(|error| error.to_string())?;
    }
    let path = data
        .join("applications")
        .join(format!("{}.desktop", crate::IDENTIFIER));
    replace(&path, entry.as_bytes()).map_err(|error| error.to_string())
}

/// The entry that starts `image`; `None` for a path an entry cannot hold.
/// `TryExec` hides it once the image is gone.
fn desktop_entry(image: &str) -> Option<String> {
    Some(format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name={}\n\
         Exec={}\n\
         TryExec={}\n\
         Icon={}\n\
         StartupWMClass={}\n\
         StartupNotify=true\n\
         Categories=Education;Office;\n\
         Terminal=false\n",
        crate::PRODUCT_NAME,
        crate::autostart::quoted_program(image)?,
        // A string value: only the backslash needs escaping, and
        // `quoted_program` already refused control characters.
        image.replace('\\', "\\\\"),
        crate::IDENTIFIER,
        crate::IDENTIFIER,
    ))
}

/// Writes `contents` beside `path` and renames it over, so the desktop never
/// reads half a file; leaves an identical file alone.
fn replace(path: &Path, contents: &[u8]) -> io::Result<()> {
    if fs::read(path).is_ok_and(|current| current == contents) {
        return Ok(());
    }
    fs::create_dir_all(path.parent().expect("the path has a folder"))?;
    let mut partial = path.as_os_str().to_owned();
    partial.push(".partial");
    fs::write(&partial, contents)?;
    fs::rename(&partial, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_absolute_xdg_data_home_counts() {
        let home = Some(OsString::from("/home/a"));
        assert_eq!(
            data_home(Some("/data".into()), home.clone()),
            Some(PathBuf::from("/data"))
        );
        for xdg in [None, Some("data".into())] {
            assert_eq!(
                data_home(xdg, home.clone()),
                Some(PathBuf::from("/home/a/.local/share"))
            );
        }
        assert_eq!(data_home(None, None), None);
    }

    #[test]
    fn the_entry_starts_the_image_by_its_quoted_path() {
        assert_eq!(
            desktop_entry("/home/a b/Rhythm.AppImage").unwrap(),
            format!(
                "[Desktop Entry]\nType=Application\nName={product}\nExec=\"/home/a b/Rhythm.AppImage\"\nTryExec=/home/a b/Rhythm.AppImage\nIcon={id}\nStartupWMClass={id}\nStartupNotify=true\nCategories=Education;Office;\nTerminal=false\n",
                product = crate::PRODUCT_NAME,
                id = crate::IDENTIFIER,
            )
        );
        let entry = desktop_entry(r"/home/a\b/$x.AppImage").unwrap();
        assert!(entry.contains(r#"Exec="/home/a\\\\b/\\$x.AppImage""#));
        assert!(entry.contains(r"TryExec=/home/a\\b/$x.AppImage"));
        assert!(desktop_entry("/home/50%/Rhythm.AppImage").is_none());
        assert!(desktop_entry("/home/a\nb/Rhythm.AppImage").is_none());
    }

    #[test]
    fn the_entry_and_icons_are_copied_and_follow_a_moved_image() {
        let dir = std::env::temp_dir().join(format!("rhythm-launcher-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let (mount, data) = (dir.join("mount"), dir.join("data"));
        let icon = format!("{}.png", crate::IDENTIFIER);
        for size in ICON_SIZES {
            let apps = mount
                .join("usr/share/icons/hicolor")
                .join(size)
                .join("apps");
            fs::create_dir_all(&apps).unwrap();
            fs::write(apps.join(&icon), size).unwrap();
        }
        let entry = data
            .join("applications")
            .join(format!("{}.desktop", crate::IDENTIFIER));

        install_in(&data, &mount, Path::new("/old/Rhythm.AppImage")).unwrap();
        install_in(&data, &mount, Path::new("/new/Rhythm.AppImage")).unwrap();
        let written = fs::read_to_string(&entry).unwrap();
        let icons: Vec<_> = ICON_SIZES
            .iter()
            .map(|size| {
                fs::read_to_string(
                    data.join("icons/hicolor")
                        .join(size)
                        .join("apps")
                        .join(&icon),
                )
                .unwrap()
            })
            .collect();
        let files: Vec<_> = fs::read_dir(data.join("applications"))
            .unwrap()
            .map(|file| file.unwrap().file_name().into_string().unwrap())
            .collect();

        // Without the image's icons nothing is written.
        fs::remove_dir_all(mount.join("usr/share/icons/hicolor/512x512")).unwrap();
        let missing = install_in(&dir.join("other"), &mount, Path::new("/x.AppImage"));
        let other_written = dir.join("other/applications").exists();
        fs::remove_dir_all(&dir).unwrap();

        assert_eq!(written, desktop_entry("/new/Rhythm.AppImage").unwrap());
        assert_eq!(icons, ICON_SIZES);
        assert_eq!(files, [format!("{}.desktop", crate::IDENTIFIER)]);
        assert!(missing.is_err());
        assert!(!other_written);
    }
}
