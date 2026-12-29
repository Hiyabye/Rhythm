# Studium (reading-room seats)

Area instructions for `crates/core/src/studium/` (in `rhythm-core`), the GPUI app's `apps/desktop/src/studium/` and tray and the `storage/studium*.rs` modules. The root `AGENTS.md` (project-wide rules) applies too.

- `crates/core/src/studium/`: separate fixed reading-room catalog (`rooms.rs`), pure UTF-8/CP949 seat parsers (`parser.rs`, optional geometry in `parser_layout.rs`), payloads (`model.rs`), bounded seat session over the crate transport (`network.rs`; the route validator is `rhythm_sources::studium`), shared manual/automatic in-memory job controller (`controller.rs`, timer in `controller/automatic.rs`), the admission helpers at the Store boundary (`jobs.rs`, with the command and lifecycle tests in `jobs/tests.rs`) and the seat-alert runtime (`notification.rs`, clicks through `crate::shell::Ui`). The methods the UI calls are `App::studium()` (`crates/core/src/app/studium.rs`). The GPUI app implements `StudiumViews` so maintenance pauses display work and turning Studium off closes the mini window. The 열람실 page owns the answer view (toolbar with 지금 확인 and the 자동 확인 switch, selectable room rows, the shown room's count, number list, search and seat map); 설정 › 열람실 (`apps/desktop/src/studium/settings.rs`) owns the room checklist, interval presets, favorite/alert editors and the notification-policy read. Map clicks save favorites at once; no save starts a check. Its collection is separate from archive sources and AI; seat alerts share proactive permission, quiet hours, rate policy and native senders.
- **Contracts live in `docs/ARCHITECTURE.md`:** "Studium seat checks" (preferences, favorites, controller, automatic timer, result states, source-time age policy, disable/maintenance), "Studium seat map", "Studium seat alerts", "Studium mini window and tray", and under "Transport, resources and safe rendering" the `Access::Studium` routes and the seat-origin TLS paragraph. Read the matching section before changing that part, and change the doc with the code.

## Rules

- **No implicit requests:** school requests come only from an explicit `App::studium().start` (also the tray's 지금 확인, or the mini window's `App::studium_mini().start`) or an automatic session explicitly started by `App::studium().automatic_start` (the page's or mini window's 자동 확인 switch, or `App::studium_mini().set_automatic(true)`). Enablement, navigation, room selection, preference/favorite/alert/interval saves, search, map clicks, mini open/close/view/on-top/show-main (from the page or the tray), startup, re-enable, restore and maintenance recovery start no seat check and never resume automatic mode. Never add another scheduler.
- **Memory-only observations:** persist only the settings the schema table lists (rooms, display room, interval, favorites, alert rules/latches, bounded attempt accounting, hashed tokens, mini geometry). Never persist seat results, counts, numbers, source times, coordinates, raw HTML or history.
- **Honest results:** valid zero is distinct from unknown; a count-only fallback never borrows old numbers; receive time never replaces the source timestamp; count-only/failed/unchecked results never imply a preferred seat is free or a search has zero matches; stale results are labeled as previous observations. No predictions or reservations.
- **Stopping:** disablement, maintenance and exit stop and join the automatic session, the owning job, display work and notification handoffs outside the Store lock. Every admitted check holds an `AdmissionLease` until it ends; an idle timer does not.
- **Seat TLS (user decision):** `Access::Studium` alone uses native TLS with the pinned R46 root, for the server's CBC-only TLS 1.2 suites that Rustls lacks. Never fall back to the OS store, anchor an intermediate, accept invalid certificates, add another root, use a proxy or downgrade the protocol. Every other client must keep Rustls explicitly so the exception stays seat-only. Compatibility is a separate claim on each platform.
- **Mini window boundary:** `StudiumMini` (`crates/core/src/app/studium.rs`) is the only core handle a shell gives the mini window. Add a method to it only when the mini window calls it. Never expose backup, extension or credential methods, or a settings write other than the display room, through it.
- **Alerts:** request notification permission only from the existing explicit settings controls; a reserved but uncertain OS handoff is never replayed automatically.
- **Map:** never execute source HTML/CSS/scripts or add map requests; keep ○/×/★/underline states independent of color; avoid hundreds of focus targets.
- **Fixtures** must be synthetic; never commit private Studium source or captured school HTML.
- **Evidence:** fake senders, GPUI view tests and native compilation do not verify native display, click, lifecycle, tray or macOS behavior. Scope native claims to the [recorded validation runs](../../../../docs/ROADMAP.md#verification-status); view-test presses do not establish physical input, OS tray menus, monitor recovery or installed-app behavior.

## Focused checks

```sh
cargo test --locked -p rhythm studium
cargo test --locked -p rhythm-core studium
```

The ignored checks in `live_tests.rs` reach the school server. Run them only with explicit approval and never commit their output.
