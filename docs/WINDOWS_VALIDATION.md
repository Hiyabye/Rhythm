# Windows validation

What has actually been observed on Windows 11 x64. Build setup is in [Windows](WINDOWS.md).

## Sources of evidence

- **Contributor PC (PR #1 and PR #2), 2026-11-02 to 2026-11-03.** One Windows 11 Home x64 PC (build 26300, Intel Core i5-10300H, 16 GB RAM, NVIDIA GTX 1650 4 GiB, driver 552.44). Most installed-app observations used the port's old identifier `app.rhythm.windows` and builds 0.9.2–0.9.4, before the merge into the shared `io.github.hiyabye.rhythm` codebase. They do not verify the current build.
- **Contributor PC, PR #63 (`llama-server`), 2026-11-03.** The same PC. Model, socket and installed-app runs used commit `bb14e24`; workspace Clippy and tests were re-run on `8354512`, which only restricts one Metal test to macOS.
- **Contributor PC, #36 (in-app update), 2026-11-04.** The same PC (NVIDIA driver 31.0.15.5244), commit `fa86dad`, a fresh clone with `core.autocrlf=false`. Builds used a validation identifier, a disposable updater key and a loopback manifest; the evidence archive is attached to issue #36.
- **Contributor PC, #271 (v2 feed, CPU classifier, release build), 2026-11-20.** The same PC (Intel Core i5-10300H, 16 GB RAM, Windows 11 x64). A debug `--no-bundle` build with validation identifier `io.github.hiyabye.rhythm.validation` and an isolated `RHYTHM_VALIDATION_DATA_DIR` (fresh profile, not a copied v1 profile), plus inspection of the published `Rhythm_2.0.0_x64-setup.exe` release artifact against `v1.12.0`.
- **School PC, #465 (GPUI app), 2026-11-30.** A second PC: Windows 11 Education 25H2 (build 26200.9974), Intel Core i5-14400, NVIDIA GeForce RTX 4060 (driver 32.0.16.1088), one 1920×1080 monitor at 100 %. A debug `cargo build --locked -p rhythm-desktop` of commit `f8d6500` (Rust 1.100.1, installed for the run and removed afterwards) with the GPUI validation identifier and `RHYTHM_VALIDATION_DATA_DIR` (fresh profile); the full report is in issue #465.
- **GitHub CI (`windows-latest`).** Every pull request and push to `main` that touches Rust runs Clippy and tests for the workspace on a hosted Windows Server runner, including supervision tests against a fake `llama-server` and a lifecycle test of the staged real CPU build without model weights. `main` also builds the NSIS installer when packaging inputs change. These tests check supervision, not inference.

**v2 (feed and CPU classifier) on Windows (#271).** On 2026-11-20, the live feed sync, cursor update, body and files on open, feed health, categories, similar notices, CPU `llama-server` Cybercampus classification and UI semantic search ran natively on a fresh isolated profile on the contributor PC (see [v2 feed, CPU classifier and release build](#v2-feed-cpu-classifier-and-release-build-271)). Upgrading a populated v1 profile on Windows and running the installed v2 app remain unobserved.

Apart from the GPUI debug build on the school PC (#465), no second PC or VM has been tested. The only installed runs of the current codebase are the PR #63 and #36 builds under validation identifiers (see [AI on Windows](#ai-on-windows) and [In-app update](#in-app-update)).

## Automated checks on the contributor PC (PR #2, shared identifier)

| Check | Result |
| --- | --- |
| `cargo fmt --check`, workspace Clippy with `-D warnings` | Passed |
| `cargo test --locked --workspace` with the CPU worker set in `RHYTHM_WORKER_TEST_BIN` | App 348 passed, 13 ignored; CPU worker 10 unit + 4 process passed |
| GPU worker build, Clippy and tests | 14 unit + 4 process passed |
| Cloud Files preflight (`-CheckOnly`) | `0x80070186` for the local temp folder; native path test passed for Korean/space and verbatim paths |
| Restore process-abort test at each transition | Passed. Process abort is not power-loss validation |

## Installed-app observations (old identifier, builds 0.9.2–0.9.4)

| Area | Observed | Not verified |
| --- | --- | --- |
| Install and update | 0.9.2 per-user installer installed; a 0.9.1 fixture upgraded to 0.9.2 with all 10 documents and 11 resource hashes intact | Uninstall and data retention of the final build; protocol/startup cleanup |
| Archive | Bounded live import of one document per supported source (10 documents, 11 resource references, 7 distinct files); offline reopen, integrity and hash checks passed. Two `eng-research` images on `ee.sogang.ac.kr` were blocked by the allowlist as intended | Full history; Korean IME search; revisions; resource reveal after its fix |
| Window, tray, login | Login toggle wrote the quoted executable plus `--autostart` to the per-user Run key; close-to-background hid the window with app and worker running; a second launch restored the same process; manual `--autostart` started hidden | A real login, the tray menu actions, sleep/wake, scheduled sync |
| Notifications | Shortcut AUMID, CLSID and protocol registration verified; one neutral test toast handoff returned success | Visible display, click navigation and one-use tokens in running, hidden and exited states (click tests deferred by the user) |
| Backup and restore | UI preview, cancel, confirmed restore with app exit and manual relaunch; empty and populated isolated profiles restored with integrity and hash checks; previous profile retained | Model reconciliation and token invalidation in the installed app; power loss |
| Model folder (0.9.4) | Native folder picker chose a Korean path; the choice persisted across restart; reset showed the default `models` folder | Large downloads to a chosen folder in the installed release |
| Accessibility | Not tested | WebView2 scaling, keyboard/focus, screen reader, contrast, reduced motion |

## AI on Windows

Observed with the bundled `llama-server` b12068 (PR #63). Model runs used the pinned 2B/4B Q4_K_M files copied from existing local copies (size and SHA-256 matched); no weights were downloaded. Those were the generation models, retired with AI summaries (#226): the rows below show that the bundled Vulkan and CPU builds ran on this PC, and the embedding classifier, the only model Rhythm runs now, ran on Windows only in the #271 run below. The Vulkan build and the execution-mode setting were removed in #178, so the Vulkan rows are historical; Rhythm now ships only the CPU build.

| Check | Observed |
| --- | --- |
| Staging | `stage-llama.mjs` downloaded the Vulkan and CPU archives; size and SHA-256 matched the pins. VC runtime DLLs version 14.44.35211.0, Microsoft signature valid |
| Workspace Clippy and tests (`8354512`) | Passed: 369 passed, 13 ignored. The 5 `gpu_tests` (fake server) and `real_server_lifecycle_without_model_weights` (real b12068, not skipped) passed |
| Vulkan device and offload | `using device Vulkan1 (NVIDIA GeForce GTX 1650)`; `offloaded 25/25` (2B) and `33/33` (4B) layers |
| Unix socket | `llama-server --host <path>.sock` served `GET /health` over a Unix domain socket, with and without a loaded 2B model. The app still uses loopback on Windows |
| Default `npm run desktop:build` | Succeeded and produced `Rhythm_1.1.0_x64-setup.exe` |
| Installed app (validation identifier) | A rebuild with identifier `io.github.hiyabye.rhythm.pr63.validation` and an isolated `RHYTHM_VALIDATION_DATA_DIR` installed; all 55 files under `llama/cpu` and `llama/vulkan` matched the staged hashes. In the real window: registered the 2B file, completed setup in `gpu` mode, analyzed one synthetic scholarship notice on GPU (`loaded_backend` vulkan, 12.6 s), switched to `cpu` and analyzed it again (cpu, 61.0 s). Both results had the right category and deadline; the GPU result was marked as differing from the current setting. The app used loopback, and no app or `llama-server` process remained after closing the window |

Not verified: other NVIDIA GPUs or drivers, the production-identifier install with protocol/notification registration, uninstall and upgrade, 4B in the installed app, model cancellation or crash recovery in the installed app, VRAM exhaustion, memory limits, peak RAM/VRAM, OS-enforced offline operation.

## In-app update

Observed in #36: build A (1.1.0) and build B (1.1.1, updater-signed with a disposable key), both with identifier `io.github.hiyabye.rhythm.validation`, served from `127.0.0.1` over HTTP. This is the Tauri updater signature, not Authenticode or SmartScreen trust.

| Check | Observed |
| --- | --- |
| `npm run check`, `npm run test:release` | 0 errors and warnings; 24/24 passed in the LF clone. In a default `core.autocrlf=true` checkout one workflow test failed on CRLF line endings (test fixed since) |
| Independent signature checks | `verify-update.mjs` accepted B, rejected B with one byte flipped, and found the disposable key embedded in B's binary |
| First install of A | Installed per-user to `%LOCALAPPDATA%\Programs\Rhythm`; first launch opened an empty validation profile at schema 10. No SmartScreen or UAC prompt for the locally built installer, which had no `Zone.Identifier` stream |
| Automatic check | First `latest.json` request about 63 s after launch; the 1.1.1 banner appeared before any manual check |
| Tampered update | Rejected with the Korean signature message; A stayed 1.1.0 with an unchanged executable hash and the loaded `llama-server` kept running |
| Genuine update, twice | Check, download and "설치 및 다시 시작" installed B and relaunched it automatically with no further input. In the second run a GPU model was loaded (Vulkan, GTX 1650): `llama-server` exited about 670 ms before the updater process (`Rhythm-1.1.1-installer`) started, and the new app started 7 s later |
| Installed files | Executable version 1.1.1; it differs from the build output only by Tauri's 3-byte NSIS bundle-type marker. All 58 bundled runtime files (55 llama.cpp, 3 VC runtime) matched the staged hashes; A and B share the same pins, so no runtime replacement was exercised |
| Data | Both updates kept every `settings`, `ai_preferences` and `ai_models` row, the main table counts, the external model reference and selection; `integrity_check` ok, `foreign_key_check` empty |
| Shortcuts | The desktop shortcut from the first install was unchanged and not duplicated; the Start menu shortcut still pointed at the installed executable |
| Uninstall | The validation uninstaller exited 0 and kept the validation profile |

Not verified: the whole NSIS progress window (the frames were not all captured, so warnings or prompts cannot be ruled out); a downloaded (`Zone.Identifier`) update file; launching through the shortcuts; the About version text in B (it is fixed in source, so the version override does not change it); a populated archive; a runtime pin change between versions; the production identifier, the GitHub endpoint and `release.yml` with the production key; other PCs and GPUs.

## Studium

Contributor PC, 2026-11-09, on the Studium branch before it was split into PRs #182–#186: `npm run check` (zero errors/warnings), frontend production build, Rustfmt and locked all-target Clippy with `-D warnings` passed. The full locked Rust run reported **572 passed, 9 failed, 16 ignored**; all nine failures are native restore tests where this environment's Cloud Files API returns `HRESULT 0x80070001`. A separate checkout of released v1.9.0 (`2696a75`) reproduced the same nine failures in its backup tests (20 passed, nine failed, one ignored), confirming that this PC's failure predates the follow-up changes; the API failure's underlying cause is still unconfirmed. The restore security check remains intact. The focused Studium rerun reported **41 passed, 1 ignored**; the opt-in live test was run separately. The full mocked-IPC UI suite passed with **370 passed, 12 skipped**, using a 60-second per-test timeout.

An explicitly run ignored live test used the production client with Sectigo Root R46 pinned, normal Windows certificate validation, hostname verification and TLS 1.2 minimum: the common page parsed all seven rooms, and room `5` detail parsed total 102, used 54, remaining 48 with source time `2026-11-09T14:44:26Z`. No school HTML was persisted. This is a transport/parser run, not an installed-app UI check. A separate explicit layout-feature run used exactly nine requests (robots, common and seven details) and validated complete normalized layouts with 113/102/311/101/207/92/174 points for rooms 19/5/6/11/15/16/18, with each layout tied to counts, numbers and source time in the same detail response. Source times were `2026-11-09T16:19:52Z`-`16:19:56Z`. It saved no source HTML or individual coordinates; it does not establish native rendering or the macOS layout path.

The full locked follow-up Rust run reported **666 passed, 9 failed, 17 ignored**. Its failure list matches the same nine released-v1.9.0 native restore failures exactly; no additional failure appeared.

Focused follow-up checks passed: 113 Studium tests (two separate live tests ignored in the ordinary run), seven Client-level transport tests, 196 storage tests (one ignored), 27 existing proactive tests (three ignored), one restore-staging token invalidation test, and 148 Chromium/WebKit mocked-IPC screen tests (68 main Studium, 26 mini-window, 20 map and 34 existing notification/extension tests). Coverage includes same-response layout identity, geometry-only fallback, keyboard map navigation/focus recovery, readable mini guidance and cancellation waiting, dark theme, 200% content zoom, reduced motion, automatic and favorite boundaries, shared alert rate accounting, rearm/deduplication, stale token/callback rejection and read-only click navigation, mini-window shared-state events, theme races and local geometry/summary/generation rules. Mini/tray rule tests do not create native windows or OS tray icons. Rustfmt, locked all-target Clippy and frontend diagnostics passed. Command tests exercise the same admission/disable/maintenance/exit boundary functions used by the handlers; they do not run the complete native Tauri event loop. Synthetic time jumps do not establish real sleep/wake behavior, and injected connection failures do not establish an actual rejected TLS handshake.

The full follow-up Chromium/WebKit run covered 474 tests: initially 460 passed, 12 skipped and two failed because the root document returned HTTP 404 while a concurrent native build regenerated the shared preview dist directory. The exact two Chromium archive/settings tests passed unchanged on a targeted rerun after building finished, giving 462 passed scenarios and 12 skipped. This was not a single clean full-suite run. No production change was made for those two failures.

Seat notification handoff/activation tests use a fake OS sender; native Windows/macOS seat alert display and click were not observed. The patched `mac-usernotifications` library and its three cleanup tests passed a Darwin Rust type check with the dependency's documented `DOCS_RS=1` mode, which skips its Objective-C C build; no native linking, macOS test execution or app build was performed. macOS CI is configured to execute those OS-call-free dependency tests. The source and license provenance is in `src-tauri/vendor/mac-usernotifications/README.md`.

A Windows debug validation app built with `--no-bundle`. Actual UI checks covered default-off settings and no implicit job. One manual cycle returned both rooms `5` and `6` as `ready`: total/used/remaining 102/90/12 at `2026-11-09T11:08:27Z` and 311/55/256 at `2026-11-09T11:08:28Z`. Changing the displayed room during and after that cycle kept `job_id=1`. Closing without disabling and relaunching the same profile retained targets `5,6` and display room `6`, while `job_id` became null and every result was `not_checked`. Turning the extension off and on also retained preferences and started no job. Both validation processes closed normally; no school HTML was persisted. These are separate from installer/release and macOS evidence. The private original returned 404 and the browser review surface was unavailable, so no Python differential comparison ran.

The follow-up Windows debug validation build (separate identifier/profile, schema 27, no installer) exercised actual WebView2/Tauri/native-window integration: explicit mini creation/reuse, three close/reopens, extension off/on, room selection in both windows, live theme changes and always-on-top IPC. UI controls were activated with DOM events; low-level CDP input on recreated targets did not reach the checkbox, so physical input on recreated windows is not established. One explicit manual cycle from mini checked rooms 5 and 6 through the production pinned client: 102/26/76 at `2026-11-09T16:41:38Z` and 311/6/305 at `16:41:39Z` (total/used/remaining). Actual main-window SVG marker/available counts matched 102/76 and 311/305; switching rooms, opening maps and zoom/reset kept job_id=1. Relaunch retained rooms 5/6, view 5, interval 7 and favorites 1/2, with no mini, top state, automatic session, job or seat results restored. A verified main-window close with mini open exited 0. The driver initially closed the mini by mistake when using an unverified Process main-window handle; that harness failure was corrected by checking the known process main caption. No production code was changed for it. Logs/reports are outside the repo in `.tools/followup-final-native-06.log`, `.tools/followup-final-native-06-normal-close.log` and `.tools/followup-native-profile-20261110-06-artifacts/`. No school HTML or individual coordinate file was saved. Actual tray menu/tooltip appearance, monitor-change recovery, OS seat alerts, macOS app execution and installed-app UI remain unverified.

PR reconstruction on main `789b433` (v1.9.1) preserves its clock/trash migrations and adds Studium migrations 27–30. `npm run check` reported zero errors/warnings, the production build passed, and the full Chromium/WebKit suite completed in one clean run with **480 passed, 12 skipped**. Focused Studium tests reported **114 passed, 2 ignored**; the full Rust run reported **680 passed, 9 failed, 17 ignored**. The nine failures are exactly the existing native restore failures from Cloud Files `HRESULT 0x80070001`, previously reproduced on the released-v1.9.0 baseline; no additional failure or restore-security weakening was introduced. All-target Clippy with `-D warnings` and Rustfmt checks passed for this reconstruction. The preceding live-server and native-app observations remain historical evidence from the v1.9.0-based follow-up branch, not native reruns of this v1.9.1 reconstruction.

## v2 feed, CPU classifier and release build (#271)

Observed on 2026-11-20 on the contributor PC (Intel Core i5-10300H, 16 GB RAM, Windows 11 x64) with a debug `--no-bundle` build using validation identifier `io.github.hiyabye.rhythm.validation` and an isolated `RHYTHM_VALIDATION_DATA_DIR` (fresh profile, leaving the installed production v2.0.0 app and real profile untouched), plus static checks on the published `v2.0.0` Windows installer.

| Check | Observed |
| --- | --- |
| Live feed sync and cursor update | First feed sync succeeded (45 notices for the subscribed boards); a subsequent cursor update succeeded |
| Body and files on open | Opening feed notices fetched their bodies and attached files from the school |
| Feed health, categories and similar notices | `설정 → 게시판` showed feed health with no public-board crawl; feed category filters and reader similar notices worked |
| Semantic search (CPU query embedding) | With Qwen3-Embedding 0.6B on CPU `llama-server`, paraphrase query `"집에가고싶다"` returned 20 meaning-similar notices (including dormitory/housing notices such as 기숙사 입사 절차, 오늘의 집 광고, 겨울학기 기숙사 모집) |
| Cybercampus CPU classification | First Windows CPU classifier run: collected and classified 36 Cybercampus notices on CPU `llama-server` in about 10 minutes (4 active/submission-required items confirmed) |
| Process cleanup on exit | After closing the app, no `rhythm.exe` or `llama-server.exe` process remained |
| Release installer size (`v2.0.0` vs `v1.12.0`) | Published `Rhythm_2.0.0_x64-setup.exe` is 20,105,718 bytes vs `Rhythm_1.12.0_x64-setup.exe` at 24,079,181 bytes (3,973,463 bytes / ~3.79 MiB smaller compressed NSIS setup; `llama/vulkan/` absent, `llama/cpu/` only) |
| Release `rhythm.exe` `strings` check | Extracted `rhythm.exe` (33,082,368 bytes) from `Rhythm_2.0.0_x64-setup.exe` had zero matches for builder home/checkout paths (`C:\Users\`, `runneradmin`, `D:\a\Rhythm`, `/Users/`); only remapped neutral prefixes (`C:\cargo\...`) appeared |

Not verified: upgrading a copied populated v1 profile on Windows (this run used a fresh isolated profile), installed-app v2 execution, other Windows PCs or CPUs, and Windows Credential Manager cleanup of retired remote AI keys.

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
