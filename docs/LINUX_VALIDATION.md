# Linux validation

What has actually been observed on Linux x86_64 (#647). Linux is supported since the v3.1.0 release AppImage, built on Ubuntu 22.04, ran on the maintainer's Arch desktop (Wayland and X11) and in a fresh Ubuntu 24.04 VM, the support bar set by the user on 2026-12-13 (see [Release AppImage](#release-appimage-phase-4)). How the AppImage is built and updated is in [Architecture](ARCHITECTURE.md#packaging-and-ci).

## Sources of evidence

- **Arch Linux desktop, 2026-12-12 to 2026-12-13.** The maintainer's desktop: Arch Linux (rolling, glibc 2.44, kernel 7.3 zen), GNOME Shell 51 on Wayland, one 2560×1440 monitor at 125 %, AMD Ryzen 7 9800X3D, NVIDIA GeForce RTX 5070 Ti (driver 620.85), 30 GB, OpenSSL 4.1.1, fuse3 3.18. Debug and release **validation** builds (`io.github.hiyabye.rhythm.gpui.validation`), always with a scratch profile (`RHYTHM_VALIDATION_DATA_DIR`) and, where a check writes desktop files, scratch `XDG_CONFIG_HOME`/`XDG_DATA_HOME`. Driven with ydotool and read from portal screenshots and `dbus-monitor`; some steps were clicked by the maintainer.
- **Arch Linux desktop, 2026-12-13, production app.** The same desktop running the published v3.1.0 AppImage (downloaded from the release, checksum checked) as the production app, by the narrow exception in `AGENTS.md`: with a fresh `HOME`, `XDG_CONFIG_HOME`, `XDG_DATA_HOME`, `XDG_CACHE_HOME` and `XDG_STATE_HOME` in a scratch folder, deleted afterwards, so nothing reached the real home. Once on Wayland and once under X11. GNOME 51 ships no Xorg session, so X11 means XWayland with `WAYLAND_DISPLAY` unset (`xprop` listed the window with `WM_CLASS` `io.github.hiyabye.rhythm` and the app's pid).
- **Ubuntu 24.04 VM, 2026-12-13, production app.** A fresh Ubuntu 24.04.5 LTS desktop (GNOME Shell 46 on Wayland, glibc 2.39, OpenSSL 3.0.13, fuse3 3.14, Korean locale) in QEMU/KVM on that desktop, with virtio-vga and no 3D, so GPUI rendered in software. The published v3.1.0 AppImage ran as-is from `~/다운로드` in the user's own home; the VM was reset to its clean snapshot afterwards. Driven through QEMU input events and read from screenshots and `dbus-monitor`.
- **GitHub CI (`ubuntu-22.04`).** Every pull request and push to `main` that touches Rust runs workspace Clippy and tests there (the AppImage's glibc floor), and builds and unpacks a validation AppImage when packaging inputs change, checking that it loads its bundled OpenSSL. Compilation and tests on a runner are not a run of the app.


## Build and run (#649, #650)

| Check | Observed |
| --- | --- |
| Checks | Workspace `cargo clippy --all-targets -D warnings` clean; `cargo test -p rhythm` (530 at the time) and `-p rhythm-core` (702) pass; `npm run test:desktop` and `test:release` pass |
| llama.cpp | `node scripts/stage-llama.mjs` downloaded and verified the pinned `ubuntu-x64` archive and staged `llama-server`, its libraries and the CPU backends (43 MB); `real_server_lifecycle_without_model_weights` passed against it (the real server started and refused a non-GGUF file) |
| First window | The setup screen drew on Wayland and, through XWayland, on X11 (with the window manager's title bar) |
| Title bar (#650) | GNOME Wayland leaves decorations to the app, so windows draw their own title bar; with a real pointer: drag, minimize, maximize, close, double-click to maximize and restore |

## Page walk (phase 1)

A debug validation build at d1dfc2c with a populated scratch profile and every extension on; 서강대학교 공지 was turned on for one feed sync (approved).

| Area | Observed |
| --- | --- |
| First-run setup | All eight steps render and save |
| Pages | 오늘, 받은 소식, 검색, 보관함, 기회, 과제·마감, 캘린더, 열람실, 식단, 휴지통 and both board pages render; the feed sync stored 69,431 notices in about 35 s; 식단 showed this week and 캘린더 the academic events |
| Reader | Opens; Esc returns focus to the row; the unread count drops; revisions, attachments, found dates and similar notices show |
| File reveal | 저장 폴더에서 보기 opens Files with the file selected and never runs it |
| Settings | All seven panes and 게시판 render |
| Scrolling | The wheel scrolls pages and the mini window |
| Tray (ksni, GNOME's AppIndicator extension) | The icon shows; left and right click open the menu; 열람실 현황 expands; 열기 reopens a closed window with 창을 닫아도 계속 실행 on; 종료 quits and leaves no `llama-server` |

## Windows and integrations (phase 2)

| Check | Observed |
| --- | --- |
| Window size under the app's frame (#653) | The mini window opened at 382×516 logical (380×480 content plus the 34 px title bar and 1 px border), showed all its content without scrolling, saved 380×480 on 미니 창 닫기 and after closing while maximized, and reopened at that size. The main window reopened from the tray measured 1182×836 (1180×800 content); the first window of a launch still opens at the plain size |
| Resizing from the frame edges (#660) | With ydotool drags: the main window's corner, left and top edges move only their own sides; the mini window's corner too. At the minimum a reopened main window stops at 642×576 logical (640×540 content) and the mini window at 302×296 (300×260 content); the first main window of a launch still stops at the plain minimum |
| Login item (#654) | With scratch `XDG_CONFIG_HOME`, from a copy of the build in a folder named with a space, `"`, `$`, `` ` `` and `\`: 로그인 시 자동 시작 wrote `<identifier>.desktop`; GLib's `GDesktopAppInfo` loaded it and its `Exec` parsed to exactly that executable and `--autostart`; the switch read it back as on, `X-GNOME-Autostart-enabled=false` as off with the mismatch note; on rewrote and off removed it; a folder with `%` was refused with the error line. A real login starting the app was not tried |
| Controls Linux cannot honor (#655) | Before the notification sender, the 알림 switch stayed off with Linux에서는 아직 알림을 보낼 수 없습니다.; the mini window shows no 항상 위에 표시 on Linux |
| Notifications (#656) | With `dbus-monitor`: a due todo reminder went out as one `Notify` (할 일 알림, its time, the `default` action 열기) and GNOME showed it; a click delivered `ActivationToken`, `ActionInvoked(default)` and `NotificationClosed(2)` and opened 캘린더 on that day; closing one with its X sent only `NotificationClosed` and it was not sent again; no test suite sends a `Notify`. 설정 › 알림·백그라운드 read 허용됨 with only the refresh button |
| Reduced motion (#659) | With a temporary probe (not committed): GNOME's `reduced-motion` = `reduce` turned the app's flag on and off within 200 ms while running and about 0.5 s after a launch; `enable-animations` alone changes nothing (user decision) |
| Raising windows (#662, #663) | With the build identifier as every window's `app_id`: 미니 창 열기 and 기본 창 열기 bring the other window forward, also from minimized; a clicked reminder brought the minimized or covered main window forward on 캘린더 with GNOME's token, where a control build without the token left it behind GNOME's "is ready" notice; the tray's 열기 brings it forward with the token the AppIndicator extension sends (`ProvideXdgActivationToken`) |
| Cybercampus login in the Secret Service (#664) | GNOME Keyring: `live_os_store_round_trip` (ignored, run once by hand) saved, read back and deleted a made-up login; with a made-up login stored and no eClass request, 설정 › 사이버캠퍼스 read 20269999 계정 저장됨 and 저장된 로그인 정보 삭제 removed it |
| Studium seat TLS on OpenSSL (#658) | Live, approved: the live seat test passed with only the pinned root (`SSL_CERT_FILE=/dev/null`); one 지금 확인 of 로욜라 인벤토 II finished (빈 좌석 29석, numbers included); OpenSSL offers one of the seat server's three suites |

## AppImage (phase 3)

| Check | Observed |
| --- | --- |
| Build (#666) | `npm run desktop:build -- --debug` built the validation AppImage with the pinned appimagetool and runtime; `ldd` in its AppDir resolved the app's OpenSSL from `usr/lib` and `llama-server`'s OpenSSL 3, libstdc++ and libgomp from its own folder; it mounted through FUSE and drew the 시작 screen. Built on Arch, it bundled OpenSSL 4 |
| App menu entry (#668) | A debug validation AppImage at a path with a space wrote `<identifier>.desktop` (`desktop-file-validate` passed; GLib parsed `Exec` back to the image) and both icons; the dash showed the icon and notification banners read Rhythm Validation with the icon, where they had read Unknown; launched from another folder, the entry followed the image |
| Second launch (#668) | A launch from Activities while the window sat behind another app forwarded GNOME's token and brought the running window forward with no second process; a launch from a terminal without a token showed only GNOME's "is ready" notice |
| In-app update (#667, #670) | Two release validation AppImages, 3.0.7 and 3.0.8, with a disposable key and a loopback `latest.json` holding only `linux-x86_64-appimage`. From a read-only folder: announced, downloaded and verified, then the unwritable-folder guidance with the image unchanged. From a writable folder: the image at the same path became 3.0.8, 3.0.7 exited 0 and 3.0.8 started from that path within a second on the same profile (버전 3.0.8, 최신 버전입니다), no staged file left. The first run found #669 (the old image's mount and helper stayed until the new app quit); after the fix only the new mount remained |
| Removal | Deleting the image, its menu entry and icons removes the app; the profile stays |

## Release AppImage (phase 4)

The published v3.1.0 AppImage as the production app (`io.github.hiyabye.rhythm`, `Rhythm`), on the Arch desktop under a scratch home and as-is in the Ubuntu 24.04 VM. 서강대학교 공지 (one feed sync per launch) and one 열람실 check were approved; no model was downloaded, no notice was opened in the reader and no eClass login was used.

| Check | Arch, Wayland | Arch, X11 (XWayland) | Ubuntu 24.04 VM |
| --- | --- | --- | --- |
| Launch | Mounted through FUSE and drew the 시작 screen with the app's title bar; profile, menu entry and icons went to the scratch `XDG_DATA_HOME` (`desktop-file-validate` passed) | Relaunch on the same profile skipped setup; the window manager drew the title bar; a stale `run/instance.sock` from the last quit was replaced | Mounted and drew the 시작 screen in the light system theme with software rendering; the menu entry's `Exec` and the autostart entry quoted the path inside `~/다운로드` |
| Setup and pages | All seven steps; the feed sync stored 69,427 notices (7,696 in the three subscribed boards); 오늘, 받은 소식, 검색, 보관함, 캘린더, 열람실, 식단, 휴지통 and 설정 drew real data | Every page again; the launch sync added two notices | All seven steps and the same pages with real data |
| Network paths | 열람실 지금 확인 found 빈 좌석 2석 through the image's own OpenSSL 3 on a system with OpenSSL 4; 업데이트 확인 read the published `latest.json`: 최신 버전입니다 (버전 3.1.0) | — | — |
| Notification | A due reminder went out as `Notify` from `Rhythm`; the banner read Rhythm (a generic icon, since the menu entry was only in the scratch home); a click sent GNOME's `ActivationToken` and `ActionInvoked` and brought the window forward on 캘린더 | Same `Notify`; the click made the window the active X11 window on 캘린더 | The banner read Rhythm with the app icon; a click reopened the hidden window on 캘린더 (GNOME 46 sends no activation token) |
| Window closed, tray | With 창을 닫아도 계속 실행 the app stayed in the tray (StatusNotifierItem); 열기 brought the window forward; 종료 quit with exit 0 | 열기 made the window active; 종료 quit with exit 0 | Ubuntu's AppIndicator extension showed the icon; 열기 brought the window forward; 종료 quit |
| Menu entry, second launch | — | — | The dock and the app grid showed the icon; launching Rhythm from the app grid while it ran brought the window back with no second process |
| Login item | 로그인 시 자동 시작 wrote the entry to the scratch `XDG_CONFIG_HOME`; GLib's `GDesktopAppInfo` loaded it and parsed `Exec` to the image and `--autostart` | — | After a reboot, the automatic login started the image with `--autostart` in its own GNOME app scope and opened the window |
| After quitting | No process, FUSE mount or `llama-server` left | Same | After the login-started run: no process or mount left |

Only an image started by a `systemd-run` service left dead `/tmp/.mount_*` mounts behind: systemd stops what remains of the unit when the app exits, including the runtime's FUSE helper. That is a property of the test harness; an image started from a shell, the app grid or the login did not.

**In-app update from the published release (2026-12-13).** The published v3.1.0 AppImage (its checksum matched) ran as the production app on the Arch desktop (Wayland) under a fresh scratch home and scratch `XDG_*` folders, with setup skipped and no extension on. About a minute after launch the automatic check read the published `latest.json`, and 데이터 및 정보 showed 새 버전 3.2.0. 다운로드 및 설치 downloaded and verified the v3.2.0 image against the production key and asked to install. 설치 및 다시 시작 replaced the image at the same path (its SHA-256 then matched the release's `.sha256`); 3.1.0 exited 0, and 3.2.0 started from that path within a few seconds on the same profile, with no setup screen, 버전 3.2.0 and 업데이트 확인 answering 최신 버전입니다. The old image's mount and FUSE helper were gone, the new app held no descriptor of them, no staged `.rhythm-update-*` file was left and the menu entry still pointed at the image. After quitting, no process or mount remained.

## Agent CLI (#585)

The Arch desktop on 2026-12-13, with a debug build and a debug validation AppImage of `main` after #681, a scratch profile and a fresh `HOME` (so the launcher went to a scratch `~/.local/bin`) and scratch `XDG_*` folders. Only local extensions were on; no feed sync ran.

| Check | Observed |
| --- | --- |
| Switch and launcher | Turning AI 에이전트 연결 on in 설정 › 확장 기능 wrote `~/.local/bin/rhythm-validation` (mode 0755, the marker line, `exec '<app>' cli "$@"`) and added the AI 에이전트 연결 pane; turning it off removed the file (the folder stayed) and the pane. A relaunch with the switch on or off wrote or removed the launcher the same way; an unrelated file in the folder and a file of that name without the marker were left alone |
| Pane | Light and dark, maximized and at the 640 px minimum width (pane list as tabs): the launcher's path with the PATH hint, the full command `'<executable>' cli`; 복사 showed 전체 명령을 복사했습니다 and the clipboard held exactly that command |
| Replies, app running | Through the launcher: `today` with each part disabled or filled as its extension was off or on, `interests` and `calendar` with data, `extension_off` while the extension was off, `not_found`, `invalid` for an unknown command and a range over 62 days (exit 2), `extension_off` for every command after the switch went off (exit 1) |
| Replies, app closed | After quitting (exit 0), the launcher answered from the profile within 0.1 s, with the quit's stale sockets still in `run/` |
| AppImage | From a folder with a space in its path, the launch rewrote the launcher to run the quoted image path, not its mount; replies came with the app running and closed, and no extra mount or process stayed. With the image moved, the launcher printed the `unavailable` reply and exited 1; one launch from the new folder pointed it there |

## Hover previews (#589)

The Arch desktop (GNOME 51 on Wayland and through XWayland) with a debug validation build of `main` at 2b9f3ff, a profile from `write_populated_native_profile` plus seeded courses, tasks and notice dates, and a fresh `HOME` and scratch `XDG_*` folders. Every check passed.

| Check | Observed |
| --- | --- |
| Week-pane notice card | No card at 400 ms or earlier, the card at 550 ms or later; still there 120 ms after the pointer left and gone by 600 ms |
| Near the bottom | The card flipped above its link |
| Task and course cards | The task card; the course card with its unread count and the late-deadline wording, and #707's empty sentence 해야 할 일이 없습니다 |
| 캘린더 day panel | The notice card, the card of a task past its deadline, and entries ending in an ellipsis (#705) |
| 검색 | A row's board link showed the board card; the row itself shows no card |
| Keyboard | Tab to a link showed its card; Escape closed it and kept focus on the link |
| Read state | Showing cards left the read count unchanged, on Wayland and on X11 |
| Excerpts (#704) | No `external_image` leftovers |
| Themes and X11 | Light and dark; the card under X11 (`WM_CLASS` the validation identifier) |

## Mail TLS (#586)

The Arch desktop on 2026-12-14, `main` at e173fec plus the ignored greeting tests in `crates/core/src/mail/connect.rs`, each run once with `cargo test --locked -p rhythm-core <test> -- --ignored --nocapture`. The debug test binary linked the system OpenSSL 4.1.1. Each test connects through the app's own `connect` for its preset, reads the IMAP greeting and closes: no IMAP command, no login, no credentials or keychain.

| Check | Observed |
| --- | --- |
| Sogang (`live_sogang_tls_greeting`) | The narrowed OpenSSL connection (TLS 1.2 only, security level 1, `DHE-RSA-AES256-GCM-SHA384`, peer and host-name verification on) to `mail.sogang.ac.kr:293`: connect and handshake in 0.29 s, then the greeting `* OK IMAP4 TIMS(9.4.4 2016.11.24 7.49.2016092217 7.341.2016020415) server ready protocol-version:1.0` |
| Naver, Daum, Gmail (`live_naver_tls_greeting`, `live_daum_tls_greeting`, `live_gmail_tls_greeting`) | Rustls to `imap.naver.com`, `imap.daum.net` and `imap.gmail.com` on port 993: each greeting started with `* OK` (all three in 0.71 s together); their greeting lines were not kept |

**The AppImage's OpenSSL (#718, 2026-12-14).** The same Sogang test against the OpenSSL the AppImage ships: `libssl.so.3` and `libcrypto.so.3` (OpenSSL 3.0.2, built on Ubuntu 22.04) extracted from the published v3.3.0 AppImage (its checksum matched), loaded through `LD_LIBRARY_PATH` by a debug test binary of `main` at a54644c built against Arch's OpenSSL 3.5 headers (`openssl-3` package), so the runtime library was the bundled one (`LD_DEBUG=libs` showed both initialized from the extracted folder) while the compile-time headers were not Ubuntu's. The narrowed connection completed: connect and handshake in 0.33 s, then the same greeting.

## Mail pages, deadline order and gpui-kit 1.0.0 (2026-12-14)

The Arch desktop on 2026-12-14, a debug validation build of `main` at 71bb6c1 (gpui-kit 1.0.0, #712, the email extension, #724) on GNOME Wayland, driven remotely with ydotool and portal screenshots. The profile was `write_populated_native_profile` in a scratch folder plus made-up rows written with `sqlite3`: one Gmail account with two folders (`INBOX`, `Projects/2026`) and five messages (Korean text, a body that starts with a long link, an HTML body with one listed attachment, a header-only message over the size cap), one Cybercampus course with three deadlines on the same day (09:00, 18:00 and day-only) and the Cybercampus board subscribed. The app ran with a fresh `HOME` and `XDG_*` folders and on its own D-Bus session without a secret service, so no keyring was reached and no prompt appeared; it made no network request (서강대학교 공지 off, no 새로고침 or 연결 확인).

| Check | Observed |
| --- | --- |
| Window (gpui-kit 1.0.0) | The window drew its content on Wayland: 오늘, 캘린더, 메일, 설정 and their panes |
| Deadline order (#712) | 오늘's 앞으로 7일 and 캘린더's day panel listed the 16th as 09:00, then 18:00, then the day-only deadline |
| 메일 page | Unread dots, the nested folder shown as 2026, the oversized message as 큰 메일 · 머리글만 저장, the attachment mark; the message that starts with a link previewed the text after it (#724); a search for `newsletter` found that message; opening a message showed its sender, recipients, local date, the HTML body's bold text and 첨부 파일 1개 with the note that Rhythm does not download attachments |
| 설정 › 메일 | The account with 마지막으로 받은 때 in local time, the four preset tabs, 15분마다 메일 받기 off and the privacy note |
| Password paste (#725) | With `pa ss` and CRLF on the clipboard (set by a small GTK window), Ctrl+V in 앱 비밀번호 showed 5 mask characters, with no line break and no trailing space |

An emoji in a subject drew as an empty box: this desktop has no emoji font installed (`fc-list` lists none). Early runs started from `hc exec` ended with exit status 0 a little later; the same build started as a systemd user unit stayed up through 10 GNOME overview cycles and later commands, so those exits came from the remote shell's process cleanup, not the app.

## New-mail notifications and the agent skill (2026-12-15)

The Arch desktop on 2026-12-15, a debug validation build of `main` at fd79970 plus #734 (`a914f71`) on GNOME Wayland, driven remotely with ydotool and portal screenshots. The profile was `write_populated_native_profile` in a scratch folder plus made-up rows written with `sqlite3`: 메일, 알림·백그라운드 and AI 에이전트 연결 on, 알림 and 새 메일 알림 on, 15분마다 메일 받기 and 사이버캠퍼스 off, one Gmail account with an `INBOX` (window stored in full) and a sent folder, four inbox messages of which two unread. The app ran with a fresh `HOME` (holding empty `.claude` and `.codex` folders) and `XDG_*` folders, on the real session bus through `xdg-dbus-proxy` that let it talk only to the notification server, the tray watcher, the portals and the accessibility bus: no secret service was reachable, its log shows no attempt, and no prompt appeared. It made no network request.

| Check | Observed |
| --- | --- |
| New-mail notification (#723) | The two unread messages put in the queue while the app ran were reserved within one scheduler wake (one attempt, one token, the queue emptied); `dbus-monitor` showed one `Notify` with the summary 새 메일, the body 읽지 않은 새 메일 2통이 도착했습니다. and a `default` action, and GNOME showed that banner. Clicking it sent `ActivationToken` and `ActionInvoked`, the window went from 오늘 to 메일 and the token was used. In a later round with the window on 오늘 and minimized, the click brought it back on 메일. Going past the shared limit was not tried |
| 설정 › 메일 | 새 메일 알림 on with 알림·백그라운드에서 알림 활성화도 켜야 합니다. under it, beside 15분마다 메일 받기 off |
| Agent skill (#732) | The launch with AI 에이전트 연결 on wrote `~/.claude/skills/rhythm-validation/SKILL.md` and `~/.codex/skills/rhythm-validation/SKILL.md` (the same bytes) beside the launcher; the pane listed both paths and the note named `mails, mail 번호` (#734). Through the launcher, `mails --limit 2` and `mail 3` returned the made-up mail with `seen` still false, and `skill` printed the installed file without its marker line. Turning the switch off removed both skill folders and the launcher; `.claude` and `.codex` stayed |

## Not verified

- The reader and attachment downloads in the production app; a production AppImage update in the Ubuntu VM or from a read-only folder.
- Other distributions and desktops: KDE (KWallet, its tray and notifications), an Xorg session (as opposed to XWayland).
- A real eClass login and sync, notification digests and seat alerts, embedding with a real model on Linux (`llama-server` never started in these runs because AI 분류 was off).
- The startup (refused-open) window's title bar, and always-on-top on X11 (hidden by user decision).
- The agent CLI and its skill in a release build, under X11 and in the Ubuntu VM.
- The reader's similar-notice preview card (it needs AI vectors).
- Mail: any login, check or sync of a real account; the mail code inside a release AppImage (the bundled OpenSSL was tried only through a test binary); the 주소 field's paste.
