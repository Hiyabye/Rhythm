# gpui-component 1.0.0 (Korean locale patch)

Rhythm uses this fixed copy through its root `[patch.crates-io]` entry, so the controls supplied by `gpui-kit` speak Korean. This addresses the English component strings found in the #356 GPUI walkthrough. The crate keeps its upstream `Apache-2.0` license; the text is in `LICENSE-APACHE`. The upstream README is kept unchanged as `README.upstream.md`.

## Provenance

- Upstream: <https://github.com/longbridge/gpui-kit>
- Package: the crates.io release `gpui-component` 1.0.0 (2026-12-14), the version `gpui-kit` 1.0.0 requires, packaged from gpui-kit `9c586e3a6ee147841a75aed97a33dcc8f47a870f` at `crates/component` (kept in `.cargo_vcs_info.json`).
- SHA-256 of the published `.crate`, equal to the `cksum` of `gpui-component` 1.0.0 in the crates.io index (the root patch replaces the registry entry, so Rhythm's `Cargo.lock` holds no checksum for it): `9f7120d6584a1008974c4cd47085dc7e3a418db22dc499fa2fac062961300339`.
- The packaged files were extracted from that `.crate`. Apart from the changes below, they are verbatim, including the license file.

## Local changes

**Korean locale.** `locales/ui.yml` adds a `ko` entry to every one of its 133 keys, top-level ones such as `Copy` included. Labels use short Korean macOS-style wording and Rhythm's Edit menu terms; months and weekdays use `1월`…`12월` and `일`…`토`, and sentences use polite Korean. No translation keys or existing locales were changed. A file-header comment records Rhythm's modification.

**Rebuild tracking.** `build.rs` declares `cargo:rerun-if-changed=locales`, with a comment recording the local patch. Cargo therefore expands the `t!` macros again when a Korean value changes instead of leaving stale strings in an incremental build.

**Eased button hover (Rhythm #570, user decision 2026-12-10).** `src/button/button.rs` is the only patched Rust source. A `Button` no longer switches to its hover colors through a paint-time `.hover()` refinement: an invisible `hover_tracker` child (a `canvas` with its own non-blocking hitbox, since `on_hover` is taken by tooltips and callers and GPUI allows only one) records the pointer in window state, and `eased_colors` mixes the normal colors towards the hover colors by a gpui-base `motion::transition` level (80 ms in, 180 ms out, kept under reduced motion as a color change; RGB mix where a transparent end takes the other end's color). Interactive buttons gain `.relative()` for that child unless the caller set a position (an `.absolute()` button keeps it). Selected, pressed (including upstream's caller style from `Button::active`), disabled and group-hover styling are unchanged. Every change carries a `Rhythm (rhythm#570)` comment.

**Vendoring metadata.** The published `README.md` was renamed to `README.upstream.md` so this file could record the patch. `Cargo.toml`, `Cargo.toml.orig`, dependencies, features and the public API are unchanged; apart from `src/button/button.rs` above, so are the Rust sources under `src/`.

**Calendar header limitation.** Korean month and weekday names come from the new locale entries, but `gpui-base` (still at 1.0.0) owns the calendar header and appends its month button before its year button. `gpui-component` only supplies labels and item styling, so this patch does not change that order or claim a year-first `2026년 12월` header. Correcting it requires a separate base-crate change, not a locale-only patch here.

Rhythm's shared `init_gpui_kit` helper selects the locale with `gpui_kit::component::set_locale("ko")` immediately after `gpui_kit::init` in both the app and its view-test setup.

## Re-applying on a gpui-kit upgrade

1. Identify the `gpui-component` version required by the new exact `gpui-kit` pin. Verify the downloaded `.crate`'s SHA-256 against that version's `cksum` in the crates.io index (`https://index.crates.io/gp/ui/gpui-component`) before replacing this directory; `Cargo.lock` has none for the patched crate.
2. Extract the published files, keep every upstream license and notice, and rename the new upstream README to `README.upstream.md`. Restore this README, the modification comments, the locale rebuild-tracking line in `build.rs`, and the root patch and workspace exclusion if the replacement removed them.
3. Port every `ko` entry to the new `locales/ui.yml`, translating any newly added keys as well. Update the expected key count in `packaging_tests::every_component_locale_key_has_a_korean_translation` to the new upstream total; that test must cover every key, not only controls Rhythm uses today.
4. Compare the new component and base calendar sources. Re-check the month/year ordering instead of assuming the limitation still applies or was fixed. Port the eased button hover in `src/button/button.rs` (above) and any other separately approved local source change.
5. After the `gpui-kit` upgrade has been resolved, re-applying only this patch should change only the `gpui-component` package entry in `Cargo.lock`. The upgrade itself also changes `gpui-kit` and related package entries as Cargo resolves them. Update the lockfile offline, inspect those distinctions, then run the tests below and Rhythm's `cargo fmt`, Clippy, full `rhythm` test and CI path checks before committing the upgrade.

## Testing

From Rhythm's repository root:

```sh
cargo test --locked -p rhythm packaging_tests::every_component_locale_key_has_a_korean_translation -- --exact
cargo test --locked -p rhythm packaging_tests::the_vendored_button_keeps_its_eased_hover -- --exact
cargo test --locked -p rhythm ui_test::lists::a_selected_archive_filter_names_its_clear_button_in_korean -- --exact
```

The first test parses `locales/ui.yml` line by line, nested and top-level keys alike, and rejects a missing Korean entry or an empty value, including empty quotes. The second checks that the eased button hover is still in `src/button/button.rs` and its timings match Rhythm's `motion/mod.rs`. The third opens the real archive filter harness and checks the selected filter clear button's accessible role and Korean name. None of these tests start the app's background loops or use the real profile.
