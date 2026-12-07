# Windows validation

What has actually been observed on Windows 11 x64. Build setup is in [Windows](WINDOWS.md).

## Sources of evidence

What has been observed of the GPUI app on `main` is under [GPUI app](#gpui-app-465). The other sections record core behaviour on Windows (Rust tests, live transport runs and the core outcome of native runs of earlier releases' app, which ran the same core code); what those runs showed of that app's own windows, installer and updater is not recorded here.

- **Contributor PC (PR #1 and PR #2), 2026-11-02 to 2026-11-03.** One Windows 11 Home x64 PC (build 26300, Intel Core i5-10300H, 16 GB RAM, NVIDIA GTX 1650 4 GiB, driver 552.44). Most observations used the port's old identifier `app.rhythm.windows` and builds 0.9.2–0.9.4, before the merge into the shared `io.github.hiyabye.rhythm` codebase.
- **Contributor PC, PR #63 (`llama-server`), 2026-11-03.** The same PC. Workspace Clippy and tests ran on `8354512`.
- **Contributor PC, #271 (v2 feed and CPU classifier), 2026-11-20.** The same PC. A debug `--no-bundle` build of the v2 app with validation identifier `io.github.hiyabye.rhythm.validation` and an isolated `RHYTHM_VALIDATION_DATA_DIR` (fresh profile, not a copied v1 profile).
- **School PC, #465 (GPUI app), 2026-11-30.** A second PC: Windows 11 Education 25H2 (build 26200.9974), Intel Core i5-14400, NVIDIA GeForce RTX 4060 (driver 32.0.16.1088), one 1920×1080 monitor at 100 %. A debug `cargo build --locked -p rhythm-desktop` of commit `f8d6500` (Rust 1.100.1, installed for the run and removed afterwards) with the GPUI validation identifier and `RHYTHM_VALIDATION_DATA_DIR` (fresh profile); the full report is in issue #465.
- **GitHub CI (`windows-latest`).** Every pull request and push to `main` that touches Rust runs Clippy and tests for the workspace on a hosted Windows Server runner, including supervision tests against a fake `llama-server` and a lifecycle test of the staged real CPU build without model weights. `main` also builds the validation NSIS installer when packaging inputs change and installs and uninstalls it silently (`scripts/ci-install-check.ps1`). These tests check supervision, not inference.

Apart from the GPUI debug build on the school PC (#465), no second PC or VM has been tested. The installed GPUI app, its in-app update and upgrading a populated profile on Windows have not been observed.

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

## Restore boundaries

Restore works only on a local fixed NTFS app-data directory. The Cloud Files check rejects registered sync roots and fails closed when it cannot confirm status, but it cannot detect every third-party sync tool. Restore moves files with `MoveFileExW` and stops on ambiguous recovery artifacts. Windows has no directory fsync, so restore survives process interruption, not power loss.
