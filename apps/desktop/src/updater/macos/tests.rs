use super::{
    archive_bundle_name, archive_listing, archive_unpacked_size, install_at, kept_backup_message,
    replace, tool, validate_and_normalize_files, validate_archive_contents, InstallDir,
    ReplacementError, ENOTSUP, EROFS, INVALID, MOVE_APP, PERMISSION, RESTART_FAILED,
};
use std::{
    fs, io,
    os::unix::fs::{symlink, PermissionsExt as _},
    path::{Path, PathBuf},
    process::Stdio,
};

const IDENTIFIER: &str = "io.github.hiyabye.rhythm.updater.test";

fn workspace() -> InstallDir {
    InstallDir::new(&std::env::temp_dir()).unwrap()
}

fn bundle(parent: &Path, name: &str, identifier: &str, version: &str, marker: &str) -> PathBuf {
    let app = parent.join(name);
    let contents = app.join("Contents");
    fs::create_dir_all(contents.join("MacOS")).unwrap();
    let exe = contents.join("MacOS/rhythm");
    // A shell script is enough for codesign. Tests inject relaunch and never
    // execute this file.
    fs::write(&exe, format!("#!/bin/sh\n# {marker}\n")).unwrap();
    fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(
        contents.join("Info.plist"),
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>{identifier}</string>
<key>CFBundleShortVersionString</key><string>{version}</string>
<key>CFBundleExecutable</key><string>rhythm</string>
</dict></plist>"#
        ),
    )
    .unwrap();
    assert!(tool("/usr/bin/codesign")
        .args(["-s", "-"])
        .arg(&app)
        .status()
        .unwrap()
        .success());
    exe
}

fn archive(parent: &Path, entries: &[&str]) -> Vec<u8> {
    let output = tool("/usr/bin/tar")
        .args([
            "--no-mac-metadata",
            "--no-xattrs",
            "--no-acls",
            "--no-fflags",
            "-czf",
            "-",
        ])
        .args(entries)
        .current_dir(parent)
        .output()
        .unwrap();
    assert!(output.status.success());
    output.stdout
}

fn install<F>(parent: &Path, exe: &Path, package: &[u8], launch: F) -> Result<(), String>
where
    F: FnOnce(&Path) -> io::Result<()>,
{
    let result = install_at(exe, "2.0.0", package, launch);
    assert_eq!(
        fs::read_dir(parent).unwrap().count(),
        2,
        "only installed app and archive source remain"
    );
    result
}

fn marker(exe: &Path) -> String {
    fs::read_to_string(exe).unwrap()
}

#[test]
fn refuses_a_bundle_declaring_a_different_executable() {
    let work = workspace();
    let source = work.0.join("source");
    let exe = bundle(&work.0, "Installed.app", IDENTIFIER, "1.0.0", "old");
    let new_bundle = source.join("Rhythm.app");
    let binaries = new_bundle.join("Contents/MacOS");
    fs::create_dir_all(&binaries).unwrap();
    let plist = fs::read_to_string(work.0.join("Installed.app/Contents/Info.plist")).unwrap();
    fs::write(
        new_bundle.join("Contents/Info.plist"),
        plist
            .replace("1.0.0", "2.0.0")
            .replace("rhythm</string>", "alternate</string>"),
    )
    .unwrap();
    let candidate = binaries.join("rhythm");
    // The original name is nested code. Its signature must be embedded
    // because the updater archive omits extended attributes.
    fs::write(&candidate, fs::read("/usr/bin/true").unwrap()).unwrap();
    let alternate = binaries.join("alternate");
    fs::write(&alternate, b"#!/bin/sh\nexit 0\n").unwrap();
    for executable in [&candidate, &alternate] {
        fs::set_permissions(executable, fs::Permissions::from_mode(0o755)).unwrap();
    }
    assert!(tool("/usr/bin/codesign")
        .args(["-f", "-s", "-"])
        .arg(&candidate)
        .status()
        .unwrap()
        .success());
    assert!(tool("/usr/bin/codesign")
        .args(["-s", "-"])
        .arg(&new_bundle)
        .status()
        .unwrap()
        .success());
    verify_signature(&new_bundle);
    let package = archive(&source, &["Rhythm.app"]);
    assert_eq!(
        install(&work.0, &exe, &package, |_| panic!(
            "declared executable mismatch reached launch"
        )),
        Err(INVALID.into())
    );
    assert!(marker(&exe).contains("old"));
}

fn verify_signature(app: &Path) {
    assert!(tool("/usr/bin/codesign")
        .args(["--verify", "--strict", "--deep"])
        .arg(app)
        .status()
        .unwrap()
        .success());
}

#[test]
fn normalizes_signed_bundle_modes_and_leaves_symlinks_in_place() {
    let work = workspace();
    let source = work.0.join("source");
    let exe = bundle(&work.0, "Installed.app", IDENTIFIER, "1.0.0", "old");
    let candidate = bundle(&source, "Rhythm.app", IDENTIFIER, "2.0.0", "new");
    let new_bundle = source.join("Rhythm.app");
    let resources = new_bundle.join("Contents/Resources");
    fs::create_dir(&resources).unwrap();
    fs::write(resources.join("data"), b"content").unwrap();
    symlink("data", resources.join("alias")).unwrap();
    assert!(tool("/usr/bin/codesign")
        .args(["-f", "-s", "-"])
        .arg(&new_bundle)
        .status()
        .unwrap()
        .success());
    for (path, mode) in [
        (new_bundle.as_path(), 0o777),
        (candidate.as_path(), 0o777),
        (resources.join("data").as_path(), 0o666),
    ] {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }
    verify_signature(&new_bundle);

    let package = archive(&source, &["Rhythm.app"]);
    let archive_file = source.join("measurement.tar.gz");
    fs::write(&archive_file, &package).unwrap();
    let size = archive_unpacked_size(&archive_listing(&archive_file, "-tvzf").unwrap()).unwrap();
    eprintln!("fixture unpacked size {size} bytes");
    assert!(size >= fs::metadata(&candidate).unwrap().len());

    install(&work.0, &exe, &package, |_| Ok(())).unwrap();
    let installed = work.0.join("Installed.app");
    for (name, mode) in [
        ("", 0o755),
        ("Contents/MacOS/rhythm", 0o755),
        ("Contents/Resources/data", 0o644),
    ] {
        let permissions = fs::symlink_metadata(installed.join(name))
            .unwrap()
            .permissions();
        assert_eq!(permissions.mode() & 0o777, mode, "{name}");
    }
    assert_eq!(
        fs::read_link(installed.join("Contents/Resources/alias")).unwrap(),
        Path::new("data")
    );
    verify_signature(&installed);
}

#[test]
fn unpacked_size_limit_sums_entries_before_extraction() {
    let listing = format!(
        "-rwxr-xr-x  0 501 20 {} Dec  3 15:20 Rhythm.app/Contents/MacOS/rhythm\n\
         -rw-r--r--  0 501 20 256 Dec  3 15:20 Rhythm.app/Contents/Resources/asset\n",
        (1u64 << 30) - 256
    );
    assert_eq!(archive_unpacked_size(listing.as_bytes()), Ok(1 << 30));
    let above = listing.replace("20 256 Dec", "20 257 Dec");
    assert_eq!(archive_unpacked_size(above.as_bytes()), Err(()));
}

#[test]
fn signed_bundle_replaces_the_running_bundle_and_relaunches_at_its_path() {
    let work = workspace();
    let source = work.0.join("source");
    let exe = bundle(&work.0, "Installed Name.app", IDENTIFIER, "1.0.0", "old");
    bundle(&source, "Rhythm.app", IDENTIFIER, "2.0.0", "new");
    let package = archive(&source, &["Rhythm.app"]);
    install(&work.0, &exe, &package, |path| {
        assert_eq!(path, exe);
        assert!(marker(path).contains("new"));
        Ok(())
    })
    .unwrap();
    assert!(marker(&exe).contains("new"));
}

#[test]
fn a_failed_relaunch_restores_the_running_bundle() {
    let work = workspace();
    let source = work.0.join("source");
    let exe = bundle(&work.0, "Installed.app", IDENTIFIER, "1.0.0", "old");
    bundle(&source, "Rhythm.app", IDENTIFIER, "2.0.0", "new");
    let package = archive(&source, &["Rhythm.app"]);
    assert_eq!(
        install(&work.0, &exe, &package, |_| Err(io::Error::other(
            "launch failed"
        ))),
        Err(RESTART_FAILED.into())
    );
    assert!(marker(&exe).contains("old"));
}

#[test]
fn identity_version_signature_and_bad_archive_layouts_keep_the_app_untouched() {
    for case in [
        "wrong id",
        "wrong version",
        "bad signature",
        "two roots",
        "wrong extension",
        "symlink",
    ] {
        let work = workspace();
        let source = work.0.join("source");
        let exe = bundle(&work.0, "Installed.app", IDENTIFIER, "1.0.0", "old");
        let id = if case == "wrong id" {
            "io.github.hiyabye.other"
        } else {
            IDENTIFIER
        };
        let version = if case == "wrong version" {
            "3.0.0"
        } else {
            "2.0.0"
        };
        let candidate = bundle(&source, "Rhythm.app", id, version, "new");
        let entries = match case {
            "bad signature" => {
                fs::write(candidate, "#!/bin/sh\n# modified after signing\n").unwrap();
                vec!["Rhythm.app"]
            }
            "two roots" => {
                fs::create_dir(source.join("Next.app")).unwrap();
                vec!["Rhythm.app", "Next.app"]
            }
            "wrong extension" => {
                fs::rename(source.join("Rhythm.app"), source.join("Rhythm.folder")).unwrap();
                vec!["Rhythm.folder"]
            }
            "symlink" => {
                symlink("../outside", source.join("Rhythm.app/escape")).unwrap();
                vec!["Rhythm.app"]
            }
            _ => vec!["Rhythm.app"],
        };
        let package = archive(&source, &entries);
        assert_eq!(
            install(&work.0, &exe, &package, |_| panic!("launched: {case}")),
            Err(INVALID.into()),
            "{case}"
        );
        assert!(marker(&exe).contains("old"));
    }
}

/// Write the ustar pathname verbatim, avoiding normalization by tar when it
/// creates archives, then compress with the system gzip binary.
fn path_archive(dir: &Path, name: &str, mode: u32) -> PathBuf {
    let mut tar = [0u8; 2048];
    tar[..name.len()].copy_from_slice(name.as_bytes());
    tar[100..108].copy_from_slice(format!("{mode:07o}\0").as_bytes());
    tar[108..116].copy_from_slice(b"0000000\0");
    tar[116..124].copy_from_slice(b"0000000\0");
    tar[124..136].copy_from_slice(b"00000000000\0");
    tar[136..148].copy_from_slice(b"00000000000\0");
    tar[148..156].fill(b' ');
    tar[156] = b'0';
    tar[257..263].copy_from_slice(b"ustar\0");
    tar[263..265].copy_from_slice(b"00");
    let checksum: u32 = tar[..512].iter().map(|&byte| u32::from(byte)).sum();
    tar[148..156].copy_from_slice(format!("{checksum:06o}\0 ").as_bytes());
    let raw = dir.join("raw.tar");
    fs::write(&raw, tar).unwrap();
    let archive = dir.join("raw.tar.gz");
    let output = fs::File::create(&archive).unwrap();
    assert!(tool("/usr/bin/gzip")
        .arg("-c")
        .arg(&raw)
        .stdout(Stdio::from(output))
        .status()
        .unwrap()
        .success());
    archive
}

#[test]
fn absolute_and_dot_dot_paths_are_rejected_before_extraction() {
    let work = workspace();
    let source = work.0.join("source");
    fs::create_dir(&source).unwrap();
    let exe = bundle(&work.0, "Installed.app", IDENTIFIER, "1.0.0", "old");
    for name in [
        "Rhythm.app/file",
        "/Rhythm.app/file",
        "Rhythm.app/../escape",
    ] {
        let file = path_archive(&source, name, 0o644);
        if name == "Rhythm.app/file" {
            assert_eq!(archive_bundle_name(&file), Ok("Rhythm.app".into()));
        } else {
            assert_eq!(archive_bundle_name(&file), Err(()), "{name}");
            assert_eq!(
                install(&work.0, &exe, &fs::read(file).unwrap(), |_| panic!(
                    "invalid paths cannot launch"
                )),
                Err(INVALID.into())
            );
        }
    }
    assert!(marker(&exe).contains("old"));
}

#[test]
fn preflight_requires_one_top_level_app() {
    use super::listing_bundle_name;
    assert_eq!(
        listing_bundle_name(b"Rhythm.app/\nRhythm.app/Contents/Info.plist\n"),
        Ok("Rhythm.app".into())
    );
    assert_eq!(
        listing_bundle_name(b"Rhythm.app/\nOther.app/Contents/Info.plist\n"),
        Err(())
    );
    assert_eq!(
        listing_bundle_name(b"Rhythm.folder/\nRhythm.folder/Contents/Info.plist\n"),
        Err(())
    );
}

#[test]
fn the_post_extraction_walk_rejects_absolute_and_escaping_links() {
    let work = workspace();
    let root = work.0.join("Rhythm.app");
    fs::create_dir(&root).unwrap();
    let root = root.canonicalize().unwrap();
    fs::write(work.0.join("outside"), b"outside").unwrap();
    let file = root.join("file");
    fs::write(&file, b"regular").unwrap();
    let link = root.join("internal");
    symlink("file", &link).unwrap();
    assert!(validate_and_normalize_files(&root, &root).is_ok());
    for target in [Path::new("../outside"), file.as_path()] {
        fs::remove_file(&link).unwrap();
        symlink(target, &link).unwrap();
        assert_eq!(
            validate_and_normalize_files(&root, &root),
            Err(()),
            "{target:?}"
        );
    }
    // An intermediate path may leave the bundle and then reenter it.
    let bridge = work.0.join("bridge");
    symlink(&root, &bridge).unwrap();
    fs::remove_file(&link).unwrap();
    symlink("../bridge/file", &link).unwrap();
    assert!(link.canonicalize().unwrap().starts_with(&root));
    assert_eq!(validate_and_normalize_files(&root, &root), Err(()));
}

#[test]
fn setuid_and_setgid_modes_are_refused_even_if_the_host_would_clear_them() {
    let work = workspace();
    for mode in [0o644, 0o4755, 0o2644] {
        let file = path_archive(&work.0, "Rhythm.app/file", mode);
        assert_eq!(
            validate_archive_contents(&file),
            if mode == 0o644 { Ok(()) } else { Err(()) },
            "{mode:o}"
        );
    }
}

#[test]
fn translocated_or_unwritable_install_paths_offer_guidance() {
    let work = workspace();
    let translocated = work.0.join("AppTranslocation");
    let exe = bundle(&translocated, "Installed.app", IDENTIFIER, "1.0.0", "old");
    assert_eq!(
        install_at(&exe, "2.0.0", b"", |_| panic!()),
        Err(MOVE_APP.into())
    );
    assert_eq!(fs::read_dir(&translocated).unwrap().count(), 1);
    let parent = work.0.join("limited");
    let exe = bundle(&parent, "Installed.app", IDENTIFIER, "1.0.0", "old");
    fs::set_permissions(&parent, fs::Permissions::from_mode(0o500)).unwrap();
    let result = install_at(&exe, "2.0.0", b"", |_| panic!());
    fs::set_permissions(&parent, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(result, Err(PERMISSION.into()));
    assert_eq!(fs::read_dir(&parent).unwrap().count(), 1);
    assert!(marker(&exe).contains("old"));
    assert_eq!(
        super::folder_error(io::Error::from_raw_os_error(EROFS)),
        MOVE_APP
    );
}

#[test]
fn fallback_renames_install_the_candidate_when_swap_is_unsupported() {
    let work = workspace();
    let current = work.0.join("current");
    let staged = work.0.join("staged");
    let backup = work.0.join("backup");
    fs::write(&current, b"old").unwrap();
    fs::write(&staged, b"new").unwrap();
    replace(
        &current,
        &staged,
        &backup,
        |_, _| Err(io::Error::from_raw_os_error(ENOTSUP)),
        |from, to| fs::rename(from, to),
        || Ok(()),
    )
    .unwrap();
    assert_eq!(fs::read(&current).unwrap(), b"new");
    assert_eq!(fs::read(&backup).unwrap(), b"old");
}

#[test]
fn fallback_restores_or_reports_the_path_to_the_old_bundle() {
    for restore_fails in [false, true] {
        let work = workspace();
        let current = work.0.join("current");
        let staged = work.0.join("staged");
        let backup = work.0.join("backup.app");
        fs::write(&current, b"old").unwrap();
        fs::write(&staged, b"new").unwrap();
        let result = replace(
            &current,
            &staged,
            &backup,
            |_, _| Err(io::Error::from_raw_os_error(ENOTSUP)),
            |from, to| {
                if from == staged || (restore_fails && from == backup) {
                    Err(io::Error::other("injected failure"))
                } else {
                    fs::rename(from, to)
                }
            },
            || panic!("failed install cannot launch"),
        );
        if restore_fails {
            let Err(ReplacementError::Restore(kept)) = result else {
                panic!("expected retained backup, got {result:?}");
            };
            assert_eq!(kept, backup);
            assert_eq!(fs::read(&kept).unwrap(), b"old");
            assert!(kept_backup_message(&kept).contains(&*backup.to_string_lossy()));
        } else {
            assert!(matches!(result, Err(ReplacementError::Install(_))));
            assert_eq!(fs::read(&current).unwrap(), b"old");
            assert!(!backup.exists());
        }
    }
}
