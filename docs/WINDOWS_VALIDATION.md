# Windows validation

What has actually been observed on Windows 11 x64. Build setup is in [Windows](WINDOWS.md).

## Sources of evidence

What has been observed of the GPUI app on `main` is under [GPUI app](#gpui-app-465). The other sections record core behaviour on Windows (Rust tests, live transport runs and the core outcome of native runs of earlier releases' app, which ran the same core code); what those runs showed of that app's own windows, installer and updater is not recorded here.

- **Contributor PC (PR #1 and PR #2), 2026-11-02 to 2026-11-03.** One Windows 11 Home x64 PC (build 26300, Intel Core i5-10300H, 16 GB RAM, NVIDIA GTX 1650 4 GiB, driver 552.44). Most observations used the port's old identifier `app.rhythm.windows` and builds 0.9.2–0.9.4, before the merge into the shared `io.github.hiyabye.rhythm` codebase.
- **Contributor PC, PR #63 (`llama-server`), 2026-11-03.** The same PC. Workspace Clippy and tests ran on `8354512`.
- **Contributor PC, #271 (v2 feed and CPU classifier), 2026-11-20.** The same PC. A debug `--no-bundle` build of the v2 app with validation identifier `io.github.hiyabye.rhythm.validation` and an isolated `RHYTHM_VALIDATION_DATA_DIR` (fresh profile, not a copied v1 profile).
- **School PC, #465 (GPUI app), 2026-11-30.** A second PC: Windows 11 Education 25H2 (build 26200.9974), Intel Core i5-14400, NVIDIA GeForce RTX 4060 (driver 32.0.16.1088), one 1920×1080 monitor at 100 %. A debug `cargo build --locked -p rhythm-desktop` of commit `f8d6500` (Rust 1.100.1, installed for the run and removed afterwards) with the GPUI validation identifier and `RHYTHM_VALIDATION_DATA_DIR` (fresh profile); the full report is in issue #465.
- **Windows 11 VM, 2026-12-12.** Windows 11 Pro x64 (build 26300, ko-KR, not activated) in QEMU/KVM on the maintainer's Arch Linux desktop: 6 cores (12 threads) of a Ryzen 7 9800X3D, 16 GB, VirtIO disk and network, emulated TPM 2.0, one 1280×800 display at 100 % (work area 1280×752), a local account with OneDrive installed but not signed in. No GPU passthrough, so GPUI rendered through WARP (software). Toolchain from `setup-windows.ps1` (MSVC 14.44, SDK 10.0.26100, Rust 1.100.1, Node 26.15.0) at commit `1c7fad1`. The tester was Claude Code, driving the VM through screenshots, input events and SSH; see [Installed GPUI app in a VM](#installed-gpui-app-in-a-vm).
- **GitHub CI (`windows-latest`).** Every pull request and push to `main` that touches Rust runs Clippy and tests for the workspace on a hosted Windows Server runner, including supervision tests against a fake `llama-server` and a lifecycle test of the staged real CPU build without model weights. `main` also builds the validation NSIS installer when packaging inputs change and installs and uninstalls it silently (`scripts/ci-install-check.ps1`). These tests check supervision, not inference.

The GPUI app has run on the school PC (a debug build, #465) and, installed, in the VM; no physical PC has run the installed GPUI app, and upgrading a populated profile on Windows has not been observed.

## Automated checks on the contributor PC (PR #2, shared identifier)

The CPU and GPU workers in this table were the former mistral.rs inference crates; the bundled `llama-server` replaced them in PR #63 and they no longer exist.

| Check | Result |
| --- | --- |
| `cargo fmt --check`, workspace Clippy with `-D warnings` | Passed |
| `cargo test --locked --workspace` with the former CPU worker set in `RHYTHM_WORKER_TEST_BIN` | App 348 passed, 13 ignored; CPU worker 10 unit + 4 process passed |
| Former GPU worker build, Clippy and tests | 14 unit + 4 process passed |
| Cloud Files preflight (`-CheckOnly`) | `0x80070186` for the local temp folder; native path test passed for Korean/space and verbatim paths |
| Restore process-abort test at each transition | Passed. Process abort is not power-loss validation |

## Core observations in the old Windows port (builds 0.9.2–0.9.4)

| Area | Observed | Not verified |
| --- | --- | --- |
| Archive | Bounded live import of one document per supported source (10 documents, 11 resource references, 7 distinct files); offline reopen, integrity and hash checks passed. Two `eng-research` images on `ee.sogang.ac.kr` were blocked by the allowlist as intended | Full history; revisions |
| Notifications | The WinRT toast sender (the same code that now lives in `crates/core/src/notification/windows.rs`) returned success for one neutral test toast handoff | Visible display, click navigation and one-use tokens in running, hidden and exited states (click tests deferred by the user) |
| Model folder (0.9.4) | A chosen folder with a Korean path persisted across a restart, and a reset returned to the default `models` folder | Large downloads to a chosen folder in an installed app |
| Backup and restore | Confirmed restore with app exit and manual relaunch; empty and populated isolated profiles restored with integrity and hash checks; previous profile retained | Model reconciliation and token invalidation in an installed app; power loss |

## AI on Windows

Observed with the bundled `llama-server` b12068 (PR #63). The embedding classifier, the only model Rhythm runs, ran on Windows in the [#271 run](#v2-feed-and-cpu-classifier-271); Rhythm ships only the CPU build.

| Check | Observed |
| --- | --- |
| Staging | `stage-llama.mjs` downloaded the pinned archives; size and SHA-256 matched the pins. VC runtime DLLs version 14.44.35211.0, Microsoft signature valid |
| Workspace Clippy and tests (`8354512`) | Passed: 369 passed, 13 ignored. `real_server_lifecycle_without_model_weights` (real b12068, not skipped) passed |
| Unix socket | `llama-server --host <path>.sock` served `GET /health` over a Unix domain socket. The app still uses loopback with a per-launch key on Windows |

Not verified: memory limits, peak RAM, OS-enforced offline operation.

## Studium

Contributor PC, 2026-11-09, on the Studium branch and its reconstruction on v1.9.1 (PRs #182–#186). Rustfmt and locked all-target Clippy with `-D warnings` passed. The full locked Rust run of the reconstruction reported **680 passed, 9 failed, 17 ignored**; the nine failures are native restore tests where this PC's Cloud Files API returns `HRESULT 0x80070001`, and a checkout of released v1.9.0 (`2696a75`) reproduced the same nine failures, so they predate Studium; the API failure's underlying cause is unconfirmed, and the restore security check remains intact. The focused Studium tests reported **114 passed, 2 ignored**.

An explicitly run ignored live test used the production client with Sectigo Root R46 pinned, normal Windows certificate validation, hostname verification and TLS 1.2 minimum: the common page parsed all seven rooms, and room `5` detail parsed total 102, used 54, remaining 48 with source time `2026-11-09T14:44:26Z`. No school HTML was persisted. A separate explicit layout-feature run used exactly nine requests (robots, common and seven details) and validated complete normalized layouts with 113/102/311/101/207/92/174 points for rooms 19/5/6/11/15/16/18, each tied to counts, numbers and source time in the same detail response. It saved no source HTML or individual coordinates. These are transport and parser runs, not app checks.

A Windows debug build of the Studium branch's app (v1.9.0-based) checked the core controller: one manual cycle returned rooms `5` and `6` as `ready` (102/90/12 and 311/55/256 total/used/remaining); changing the displayed room during and after the cycle kept `job_id=1`; relaunching the same profile retained targets `5,6` and display room `6` with `job_id` null and every result `not_checked`; turning the extension off and on retained preferences and started no job.

Seat notification handoff and activation tests use a fake OS sender; native Windows seat-alert display and click were not observed (closed unverified by user decision, #188). No Python differential comparison with the private original ran.

## v2 feed and CPU classifier (#271)

Observed on 2026-11-20 on the contributor PC with a debug `--no-bundle` build of the v2 app (validation identifier `io.github.hiyabye.rhythm.validation`, isolated `RHYTHM_VALIDATION_DATA_DIR`, fresh profile).

| Check | Observed |
| --- | --- |
| Live feed sync and cursor update | First feed sync succeeded (45 notices for the subscribed boards); a subsequent cursor update succeeded |
| Body and files on open | Opening feed notices fetched their bodies and attached files from the school |
| Semantic search (CPU query embedding) | With Qwen3-Embedding 0.6B on CPU `llama-server`, paraphrase query `"집에가고싶다"` returned 20 meaning-similar notices (including dormitory/housing notices such as 기숙사 입사 절차, 오늘의 집 광고, 겨울학기 기숙사 모집) |
| Cybercampus CPU classification | Collected and classified 36 Cybercampus notices on CPU `llama-server` in about 10 minutes |
| Process cleanup on exit | After the app exited, no `llama-server.exe` process remained |

Not verified: upgrading a copied populated v1 profile on Windows (this run used a fresh isolated profile), other Windows PCs or CPUs, and Windows Credential Manager cleanup of retired remote AI keys.

## GPUI app (#465)

Observed on 2026-11-30 on the school PC (see [Sources of evidence](#sources-of-evidence)) with a debug build of the GPUI app (`apps/desktop`, not shipped yet), validation identifier `io.github.hiyabye.rhythm.gpui.validation` and a fresh `RHYTHM_VALIDATION_DATA_DIR`. The tester was Claude Code on that PC, with the maintainer confirming what was on screen.

| Check | Observed |
| --- | --- |
| Build | First debug build in 3.6 minutes, exit 0, no warnings |
| First window | Sidebar and 오늘 shown; Korean text renders without missing glyphs or mixed fonts; no flicker on open or resize; title "Rhythm"; taskbar shows the app icon |
| Theme | 라이트 and 다크 switch in 설정 → 일반, both readable. Following a live Windows theme switch was not tried (Windows not activated, Personalization locked) |
| Scaling (100 %, one monitor) | Window DPI 96. Text is slightly soft next to ClearType apps (grayscale antialiasing; #475). Below about 772 px window width, rows in 설정 → 일반 and 데이터 및 정보 overlap their titles and buttons (#473); maximized is fine |
| Pages | Every sidebar page and 설정 pane at normal and maximized width: nothing empty, clipped or slow |
| Feed (live, approved) | After 서강대학교 공지 was turned on, the board list appeared in about a minute and notices reached 받은 소식 2–3 s after the 공지사항 board was subscribed; 검색 worked. The first sync's notices are stored read, so no sidebar count appeared. `rhythm.sqlite3` was about 302 MB (WAL about 305 MB during the sync, checkpointed on quit) |
| Korean IME (Microsoft Korean IME) | 검색 and the 캘린더 todo form: syllables committed correctly, no lost or doubled syllables, `.` and Space after a composing syllable kept it |
| Reader | Paragraphs, tables (wide ones scroll sideways) and images laid out; attachments listed; selection and Ctrl+C pasted the exact Korean text into Notepad |
| Links | A body link and 원문 열기 each opened the default browser once at the right address |
| Keyboard | At launch the first Tab focuses 본문으로 건너뛰기; Tab and Shift+Tab move through the sidebar and rows with a visible focus ring; Enter opens a row and Escape returns focus to it. After the window is reactivated, Tab continues from the last focused element |
| Dialogs | 휴지통 비우기 opens with 취소 focused and Escape cancels; 백업 만들기 opened the Korean save dialog with `Rhythm-backup.rhythm-backup` and wrote a 136.7 MB backup. Restore was not run |
| Row actions | Hovering a row's trash button hides it; clicking still moves the notice to 휴지통 (#474) |
| Calendar and 식단 | A todo with a time showed at that time; the 12/24-hour setting changed displayed times; 식단 loaded |
| Close and tray | With default settings the title-bar X quits (창을 닫아도 계속 실행 is off by default, as in the Tauri app). The tray menu has Rhythm 열기 and Rhythm 종료, plus 열람실 현황 while 열람실 is on; with close to background on, X hides the window and Rhythm 열기 restores it |
| Single instance | A second launch while the first ran (window minimized) timed out: the existing window stayed minimized and the second process showed its start error window until closed; the data lock held (#472) |
| Login item (registry, approved) | Turning it on wrote the HKCU `Run` value with `--autostart`; turning it off removed it. The `StartupApproved\Run` value Windows wrote stayed behind (harmless; removed by hand). Task Manager listed the debug build as `rhythm-desktop.exe` without a publisher |
| Mini window | 열람실 지금 확인 loaded seat status; the mini window with 항상 위에 표시 stayed above other apps and reopened at the same position |
| Quit and relaunch | Rhythm 종료 from the tray exited with code 0 and checkpointed the WAL; a relaunch showed the synced notices at once |

Not verified: a live Windows theme switch, other scales or a second monitor, a real login launch (the `Run` command line does not carry `RHYTHM_VALIDATION_DATA_DIR`), restore, AI and notifications, and the packaged app (#354).

## Installed GPUI app in a VM

Observed on 2026-12-12 in the Windows 11 VM (see [Sources of evidence](#sources-of-evidence)). Two release-profile validation installers (`RHYTHM_VALIDATION_BUILD=1`, identifier `io.github.hiyabye.rhythm.gpui.validation`, product Rhythm Validation), versions 0.0.0 and 0.0.1 of commit `1c7fad1`, built by `npm run desktop:build` with a disposable updater key (deleted afterwards) and the loopback endpoint `http://127.0.0.1:8471/latest.json`; `verify-update.mjs artifact` verified both setups and their signatures, and `verify-update.mjs binary` found the key in 0.0.1's `rhythm.exe`. `RHYTHM_VALIDATION_DATA_DIR` was set as a user environment variable, so launches from the shortcut, the `Run` value and the updater used the same scratch profile. The live feed sync and the model download were approved.

| Check | Observed |
| --- | --- |
| Workspace checks | fmt and workspace Clippy passed. `cargo test --locked --workspace --no-fail-fast`: 1,562 passed, 14 ignored, 18 failed. 17 failures are restore paths refused with `HRESULT 0x80070001` from the Cloud Files query (`CldFlt` loaded with no volume instance), as in the [Studium run](#studium); the 18th, `a_failed_restore_releases_the_operation`, timed out after 20 s, presumably for the same reason (not confirmed). `prepare-windows-restore-ci.ps1 -CheckOnly` under Windows PowerShell 5.1 reports the same `0x80070001` |
| Install | Opened from Downloads with a downloaded-file mark: SmartScreen showed its 알 수 없는 게시자 warning, and 추가 정보 → 실행 started the Korean NSIS 3.13 wizard without a UAC prompt. It installed into `%LOCALAPPDATA%\Programs\Rhythm Validation` (106.4 MB) with the expected files, uninstall key, `rhythm-win.<identifier>` protocol, AUMID key, Start menu and desktop shortcuts and VERSIONINFO; 실행하기 on the last page launched the app. The wizard used stock NSIS graphics, 설치된 앱 listed the publisher as `github`, and `rhythm.exe` had no CompanyName (changed by #613, below) |
| First-run setup | All seven steps: five extensions on, the board list (172 boards) from the live feed in about a minute, two boards subscribed, Qwen3-Embedding 0.6B (609.5 MB) downloaded and shown as 설치됨, close to background and login start on, notifications on |
| Pages | 받은 소식 (5,104 notices of the subscribed boards, with AI category chips), 검색 (69,426 notices), the reader with its locally stored body, 캘린더 with the academic calendar; taskbar icon; tray menu with Rhythm 열기 and Rhythm 종료 |
| Korean IME | 기숙사 typed with the Microsoft Korean IME; UI Automation read the field back as 기숙사; 585 highlighted results |
| AI on CPU | Searching started `llama-server`; the English query `scholarship` returned Korean 장학금 notices marked 검색어는 없지만 뜻이 비슷한 공지 |
| Notifications | 시험 알림 in setup showed 허용됨 and its toast was listed under Rhythm Validation (Windows 방해 금지 was on and was turned off for the run). A todo with an on-time reminder showed its 할 일 알림 toast at the set minute while the app ran without a window; clicking the toast brought back the running app's window, with no second process |
| Close to background and second launch (#472) | Alt+F4 closed the window and the process stayed; opening the desktop shortcut then showed the running instance's window on the same page, with one process left |
| Login item | After a restart Explorer started `rhythm.exe --autostart` from the HKCU `Run` value 9 s after boot; the window opened (로그인 후 창 숨기기 off) and the sync ran |
| Quit | Rhythm 종료 in the tray ended `rhythm.exe` and the running `llama-server.exe` within a second and removed the tray icon |
| Backup | 백업 파일 저장 wrote `Rhythm-backup.rhythm-backup` (120 MB, 69,426 notices). The save dialog opened in the install folder (changed by #613, below) and showed the name without its extension, which Windows hides by default |
| Restore | Not possible: 설정 → 데이터 및 정보 disables 백업 파일 선택 with 복원할 수 없습니다. 복원 폴더의 클라우드 동기화 상태를 확인하지 못했습니다. (HRESULT: 0x80070001). The Cloud Files check fails closed because it cannot classify the profile folder on this installation |
| In-app update 0.0.0 → 0.0.1 | 업데이트 확인 showed 새 버전 0.0.1; 다운로드 및 설치 downloaded and verified the setup and asked before 설치 및 다시 시작. The app exited, the setup ran passively (`/P /UPDATE /R`) and started 0.0.1 without arguments about 6 s after the click. File version and uninstall entry 0.0.1, the same profile (the todo kept), the `Run` value kept, no `.rhythm-update-*` folder left in `%TEMP%`. About a minute after launch 0.0.1's automatic check found nothing newer. All four requests went to 127.0.0.1, with User-Agent `Rhythm/<version>` |
| Uninstall from 설정 → 앱 | The Korean uninstaller found the running app and closed it after its prompt (which said 'OK' where the button reads 확인; changed by #613, below); afterwards the install folder, uninstall key, protocol and AUMID keys, the `Run` and `StartupApproved` values and both shortcuts were gone, and the profile and model file were kept |
| Window size | 0.0.0 opened its 1180×800 content on the 752 px work area as 1180×752 with the frame's top 19 px above the screen, so the title bar could not be dragged or its buttons used. With this fix (a debug build of the branch on the same profile) the window opened at 1180×704 content with its whole frame inside the work area (visible frame 5 to 741 px from the top) and its close button worked |
| Reminder click with the app closed | A debug validation installer of `main` at `d5ff6e6`, installed silently, on the same scratch profile. A todo's on-time reminder showed its 할 일 알림 toast at the set minute while the app ran. After 「Rhythm 종료」 in the tray (no `rhythm.exe` or `llama-server.exe` left), clicking the toast in the notification center started `rhythm.exe` with the `rhythm-win.<identifier>://reminder/<token>` argument on the scratch profile, as one process; the window opened on 오늘, not 캘린더, because `Store::open` then cleared reminder tokens with the seat-alert ones (fixed by #623, next row); new-notice tokens expire instead and were not exercised, since no notice notification was produced |
| Reminder click with the app closed opens its day (#623) | A debug validation installer of the #623 branch (`main` at `7e48b82` plus the fix), installed silently, on the same scratch profile with `RHYTHM_VALIDATION_DATA_DIR` set as a user variable. A todo on 12월 13일 at 오전 3:08 with a 하루 전 reminder showed its 할 일 알림 toast at 03:08 on the 12th. After 「Rhythm Validation 종료」 in the tray (no `rhythm.exe` left), clicking the toast in the notification center started one `rhythm.exe` with the `rhythm-win.<identifier>://reminder/<token>` argument, and the window opened on 캘린더 with 12월 13일 selected and the todo listed. The debug build's console opened in Windows Terminal beside it (debug builds use the console subsystem; release builds do not). The token lifetime (until the end of the todo's day) beyond 30 minutes was not waited out natively; core tests cover it |
| Live theme switch | With the app open and its theme on the system setting, setting `AppsUseLightTheme` to 0 and broadcasting `ImmersiveColorSet` turned the window, its content and its title bar dark at once; setting it back to 1 turned them light. Colors are WARP-rendered |
| Uninstaller language (#615) | A debug validation installer of the #615 branch. After a silent `/S` install, which saves no `Installer Language`, the uninstaller opened from the uninstall entry's command went straight to the Korean confirm page with no language dialog, and removed the app. A passive `/P` install saved 1042 (Korean); a silent uninstall then exited 0 in about a second, without a dialog, and removed the value. Before the fix, a silently installed 0.0.0 build asked for a language in an English dialog first (row above) |
| Installer and file-panel polish (#613) | A debug validation installer (3.0.5) of the #613 branch on the same VM: the installer and uninstaller pages show the Rhythm icon, the welcome and finish pages the Beat sidebar, and the line above the buttons reads Rhythm Validation 3.0.5 instead of Nullsoft Install System v3.13. The setup and `rhythm.exe` carry CompanyName Hiyabye, and 설치된 앱 shows the publisher Hiyabye. With the dialogs' remembered folders cleared (`ComDlg32` MRU keys, restored afterwards), the app started by the installer's last page opened 백업 파일 저장 in 문서. With the app running, the uninstaller's prompt read '확인'을 누르면 실행 중인 Rhythm Validation을(를) 종료합니다. above its 확인 button. Over a silent 0.0.0 install of `1c7fad1` (publisher `github`), the new wizard offered 이전 버전 removal, and a passive `/P /UPDATE` run exited 0 into the same folder with publisher Hiyabye. The 0.0.0 uninstaller first asked for a language in an English dialog, because a silent install saves none |
| Installer-specific update key only (#632) | Release-profile validation installers 0.0.0 and 0.0.1 of the #632 branch (`main` at `438b9b4` plus the change) with a disposable updater key (deleted afterwards) and the loopback endpoint; the loopback `latest.json` listed only `windows-x86_64-nsis`. Installed 0.0.0 silently; 업데이트 확인 showed 새 버전 0.0.1, 다운로드 및 설치 fetched the manifest and the 27.0 MB setup (`Rhythm/0.0.0` user agent in the server log) and asked before 설치 및 다시 시작; the passive update installed 0.0.1 (file version 0.0.1) and the app relaunched on its own. Uninstalled silently afterwards |
| Legacy interests text dropped (#631) | A debug build of the #631 branch (`main` at `bcfec69` plus the change) on a copy of the scratch profile at schema 45: it opened at schema 46 without `settings.interests`, 일반's 24시간 saved (설정을 저장했습니다) and read back from the copy as `24h`; the original profile stayed at schema 45. `cargo clippy --locked --workspace --all-targets -- -D warnings` passed; `cargo test --locked --workspace --no-fail-fast`: `rhythm` 520 passed and core 707 passed, and every failure was a restore test refused with `0x80070001` (#617) |

Not verified: a physical PC; GPU rendering, other scales and monitors, theme colors on real hardware, motion and text quality (#475; GPU passthrough is not possible on this host setup); restore (refused, above); a new-notice notification clicked while the app is not running; live GitHub update requests and a production-identifier installer (checks never build or launch a production-identity app, so only a published release exercises them). The v2.4.1 → v3 update on Windows is not planned: v2 is no longer checked (user decision, 2026-12-12).

## Restore boundaries

Restore works only on a local fixed NTFS app-data directory. The Cloud Files check rejects registered sync roots and fails closed when it cannot confirm status, but it cannot detect every third-party sync tool. Restore moves files with `MoveFileExW` and stops on ambiguous recovery artifacts. Windows has no directory fsync, so restore survives process interruption, not power loss.
