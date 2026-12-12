# Disposable updater signing fixture

Nothing trusts this test key. It was generated with Tauri CLI 2.13.0 using
`tauri signer generate --ci -p disposable -w disposable.key`. From this
directory, `tauri signer sign -f disposable.key --app-version 9.9.9 payload.txt`
wrote the fixture signature with `TAURI_SIGNING_PRIVATE_KEY_PASSWORD=disposable`.

The Tauri signer randomizes both Ed25519 signatures. Compare the framing and
authenticated fields, and verify both signatures against the fixture public key.

`payload-macos.sig`, `payload-windows.sig` and `payload-linux.sig` sign the
same dummy payload as `Rhythm.app.tar.gz`, `Rhythm GPUI_9.9.9_x64-setup.exe`
and `Rhythm GPUI_9.9.9_x86_64.AppImage` respectively.
They were generated offline with `signArtifact` from `scripts/sign-update.mjs`
using the disposable key, version and timestamp of the Tauri fixture.
