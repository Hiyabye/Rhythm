# Cybercampus connector

Area instructions for `crates/core/src/archive/cybercampus/` (in `rhythm-core`), its core handle `crates/core/src/app/cybercampus.rs` (`App::cybercampus()`) and the GPUI settings and tasks in `apps/desktop/src/settings/boards/` and `apps/desktop/src/tasks.rs`, and `storage/cybercampus.rs`. The root `AGENTS.md` (project-wide rules) applies too.

- `crates/core/src/archive/cybercampus/`: the opt-in eClass connector (#86, user decisions): `client.rs` session transport (`Reqwest::new` takes the app's `Rhythm/<version>` User-Agent), `credentials.rs` OS credential store, `parser.rs`, sync and the `Status` payload in `mod.rs`, synthetic `fixtures/`, and `fake.rs`, the scripted eClass that the app's tests also use (`test-support`). The app reaches it only through `App::cybercampus()` and the archive controller. Courses/deadlines persist in `storage/cybercampus.rs`.
- **Contract:** `docs/ARCHITECTURE.md` "Cybercampus connector" (data model, sync, session and credentials, read-only boundary, privacy). Read it before changing the connector and change it with the code.

## Rules

- Requests go only to the fixed read-only routes in `client.rs::ROUTES`; never add a submit, post, delete or confirm route. TA (조교) rooms are listed from `/ilos/main/main_form.acl` (`eclassAssistRoom` anchors), entered through `eclass_assist_room.acl`, and read for notices only through the `/ilos/cls/pf/` notice-list, notice-view and attachment-list routes; never fetch their assignment or TODO pages. TA course listing and requests run only while `settings.cybercampus_ta` is on (default off), and turning it off hides their stored sidebar rows while keeping archived notices and stored rows.
- The login (학번 + SAINT password) lives only in the OS credential store and is sent only to `/ilos/lo/login.acl`; never put it in SQLite, backups, logs or diagnostics. Cookies stay in memory.
- A rejected login must stop every automatic retry until the user saves the login again (account-lock protection) or forgets it. The stop is persisted (`cybercampus_login_guard`, migration 045: a rejection, or three unrecognised login answers in a row), so a relaunch keeps it; it holds no login data. The text of a full notice page never decides session expiry (`client::expired`: the login form, a script, or a page of a few words).
- Saving a login also subscribes its only board, 강의 공지 (#742 D6); a refused save changes no subscription.
- Fetching a notice counts as an eClass view: never refetch unchanged list rows (fingerprint in `documents.modified_at`). The first sync is historical and announces nothing.
- Its documents are personal data: AI work on them stays local.
- Ordinary tests use the scripted fake in `cybercampus/fake.rs`. A live check needs the user's account and explicit approval, runs only against a temporary profile, and must not commit captured pages or credentials. Fixtures are synthetic (`cybercampus/fixtures/README.md`).

## Focused checks

```sh
cargo test --locked -p rhythm-core archive::cybercampus
cargo test --locked -p rhythm cybercampus
```
