use super::*;
use std::cell::RefCell;

/// A scratch folder of its own, removed with everything in it.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "rhythm-appimage-update-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o755));
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// The bytes of a type 2 AppImage header, then `tail`.
fn appimage(tail: &str) -> Vec<u8> {
    let mut bytes = b"\x7fELF\x02\x01\x01\x00AI\x02".to_vec();
    bytes.extend_from_slice(tail.as_bytes());
    bytes
}

fn folder() -> (Scratch, PathBuf) {
    let dir = Scratch::new();
    let current = dir.path().join("Rhythm_1.0.0_x86_64.AppImage");
    fs::write(&current, appimage("old")).unwrap();
    fs::set_permissions(&current, fs::Permissions::from_mode(0o750)).unwrap();
    (dir, current)
}

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

fn unsupported(_: &Path, _: &Path) -> io::Result<()> {
    Err(io::Error::from_raw_os_error(EINVAL))
}

#[test]
fn the_new_appimage_takes_the_path_and_mode_and_starts() {
    for atomic in [true, false] {
        let (dir, current) = folder();
        let launched = RefCell::new(None);
        let result = if atomic {
            install_at(&current, &appimage("new"), exchange, |path| {
                launched.replace(Some(fs::read(path)?));
                Ok(())
            })
        } else {
            install_at(&current, &appimage("new"), unsupported, |path| {
                launched.replace(Some(fs::read(path)?));
                Ok(())
            })
        };
        assert_eq!(result, Ok(()), "atomic: {atomic}");
        assert_eq!(fs::read(&current).unwrap(), appimage("new"));
        assert_eq!(launched.into_inner(), Some(appimage("new")));
        let mode = fs::metadata(&current).unwrap().permissions().mode() & 0o7777;
        assert_eq!(mode, 0o750);
        // The old file and the staging file are gone.
        assert_eq!(names(dir.path()), ["Rhythm_1.0.0_x86_64.AppImage"]);
    }
}

#[test]
fn a_new_version_that_cannot_start_gives_the_path_back_to_the_old_one() {
    for atomic in [true, false] {
        let (dir, current) = folder();
        let fail = |_: &Path| Err(io::Error::other("no exec"));
        let result = if atomic {
            install_at(&current, &appimage("new"), exchange, fail)
        } else {
            install_at(&current, &appimage("new"), unsupported, fail)
        };
        assert_eq!(result, Err(RESTART_FAILED.into()), "atomic: {atomic}");
        assert_eq!(fs::read(&current).unwrap(), appimage("old"));
        assert_eq!(names(dir.path()), ["Rhythm_1.0.0_x86_64.AppImage"]);
    }
}

#[test]
fn only_appimage_bytes_replace_the_running_file() {
    let (dir, current) = folder();
    for bytes in [
        b"\x7fELF\x02\x01\x01\x00\x00\x00\x00new".to_vec(),
        b"AI\x02".to_vec(),
        Vec::new(),
    ] {
        let result = install_at(&current, &bytes, exchange, |_| unreachable!());
        assert_eq!(result, Err(INVALID.into()));
    }
    assert_eq!(fs::read(&current).unwrap(), appimage("old"));
    assert_eq!(names(dir.path()), ["Rhythm_1.0.0_x86_64.AppImage"]);
}

#[test]
fn an_unwritable_folder_changes_nothing_and_says_so() {
    let (dir, current) = folder();
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o555)).unwrap();
    // Root ignores directory permissions; the check means nothing then.
    let probe = dir.path().join("probe");
    if fs::write(&probe, b"").is_ok() {
        fs::remove_file(&probe).unwrap();
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o755)).unwrap();
        return;
    }
    let result = install_at(&current, &appimage("new"), exchange, |_| unreachable!());
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(result, Err(PERMISSION.into()));
    assert_eq!(fs::read(&current).unwrap(), appimage("old"));
}

#[test]
fn an_exchange_that_fails_otherwise_leaves_no_staging_file() {
    let (dir, current) = folder();
    let result = install_at(
        &current,
        &appimage("new"),
        |_, _| Err(io::Error::from(io::ErrorKind::PermissionDenied)),
        |_| unreachable!(),
    );
    assert_eq!(result, Err(PERMISSION.into()));
    assert_eq!(fs::read(&current).unwrap(), appimage("old"));
    assert_eq!(names(dir.path()), ["Rhythm_1.0.0_x86_64.AppImage"]);
}

#[test]
fn the_relaunched_image_inherits_no_descriptor_above_stderr() {
    use std::os::fd::AsRawFd as _;
    unsafe extern "C" {
        fn fcntl(fd: c_int, command: c_int, ...) -> c_int;
    }
    const F_SETFD: c_int = 2;
    // Without close-on-exec, like the AppImage runtime's own descriptors.
    let file = fs::File::open("/dev/null").unwrap();
    let fd = file.as_raw_fd();
    assert_eq!(unsafe { fcntl(fd, F_SETFD, 0 as c_int) }, 0);
    let script = format!("[ -e /proc/self/fd/{fd} ] && echo inherited || echo closed");
    let run = |command: &mut Command| {
        let output = command.output().unwrap();
        String::from_utf8(output.stdout).unwrap()
    };

    let plain = run(Command::new("sh").args(["-c", &script]));
    let relaunched = run(without_inherited_fds(
        Command::new("sh").args(["-c", &script]),
    ));
    drop(file);
    assert_eq!(plain, "inherited\n");
    assert_eq!(relaunched, "closed\n");
}
