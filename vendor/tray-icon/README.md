# tray-icon 0.28.0 (activation-token patch)

Rhythm uses this fixed copy through its root `[patch.crates-io]` entry, so the Linux tray (the `ksni` backend) hands Rhythm the XDG activation token that the tray host sends with a click (#647). On Wayland only such a token lets Rhythm bring its main window forward from the tray; without it GNOME shows its "is ready" notice instead. Upstream tray-icon 0.28.0 receives the token through ksni but never passes it on. The crate keeps its upstream `MIT OR Apache-2.0` license; both texts are in `LICENSE-MIT` and `LICENSE-APACHE`, and `LICENSE.spdx` is unchanged. The upstream README is kept unchanged as `README.upstream.md`.

## Provenance

- Upstream: <https://github.com/tauri-apps/tray-icon>, the crates.io release `tray-icon` 0.28.0.
- SHA-256 of the published `.crate`, matching the registry checksum Rhythm's `Cargo.lock` held for it before the patch: `0c4ea5f492c12baa44222dfec8412992f5f5ddec759282c5d270e52ab0211ebd`.
- The files were extracted from that `.crate`. Apart from the changes below, they are verbatim, including `.cargo_vcs_info.json`, `Cargo.toml`, `Cargo.toml.orig`, `Cargo.lock` and the license files.

## Local changes

Every change carries a `Rhythm (rhythm#647)` comment. All of them are in code compiled only with the `ksni` feature on Linux and the BSDs; the macOS, Windows and GTK backends are unchanged.

**Activation token.** `src/platform_impl/ksni/mod.rs` adds a process-wide slot for the last click's token, `remember_activation_token` (reads `ksni::current_xdg_activation_token()`, which ksni answers only while it handles the click) and the public `take_xdg_activation_token`. `Tray::activate` and `Tray::secondary_activate` there, and every menu item's `activate` closure in `src/platform_impl/ksni/menu.rs`, call `remember_activation_token` before they send the click's event, so a `MenuEvent` or `TrayIconEvent` handler can take the token at once. `src/platform_impl/mod.rs` makes the function public under the same `cfg` as the ksni backend, and `src/lib.rs` re-exports it at the crate root.

**Vendoring metadata.** The published `README.md` was renamed to `README.upstream.md` so this file could record the patch. Dependencies, features and the rest of the public API are unchanged.

## Re-applying on a tray-icon upgrade

1. Verify the new release's cached `.crate` against its registry checksum before replacing this directory, extract it, and rename the new upstream README to `README.upstream.md`. Restore this README.
2. Check whether upstream now exposes the tray host's activation token. If it does, drop this copy and the root patch entry and use the upstream API in `apps/desktop/src/tray.rs`.
3. Otherwise port the changes above, keeping the `Rhythm (rhythm#647)` comments, and update the checksum and version here.
4. Update `Cargo.lock` offline: the patch itself changes only the `tray-icon` package's source line. Then run Rhythm's `cargo fmt`, Clippy and `rhythm` tests, and a native Linux check that the tray's 열기 brings a minimized main window forward on GNOME Wayland.
