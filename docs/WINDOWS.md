# Windows 11 x64

Rhythm supports Windows 11 x64 alongside macOS Apple Silicon. The app is the GPUI desktop app (`apps/desktop`), which renders through DirectX and needs no WebView runtime. The port came from contributor PR #1; what has actually been observed on Windows is in [Windows validation](WINDOWS_VALIDATION.md). A working build environment does not verify the installer or the app's runtime behavior.

## What ships

- An unsigned per-user NSIS installer. SmartScreen warnings are expected. A production build installs as `Rhythm`; a validation build ([which builds](ARCHITECTURE.md#gpui-app-v3), Identity) installs as the separate `Rhythm Validation` product with its own identifier, profile, notification identity and protocol. A fresh installation goes under `%LOCALAPPDATA%\Programs\<Product>`. Existing installations keep their registered directory. The installed executable is `rhythm.exe`. The installer registers the uninstall entry, Start Menu shortcut, and notification identity and protocol. Uninstall keeps user data and models; it first runs the app once to remove the agent CLI's `bin\rhythm.cmd` and its user `Path` entry (not for an update; [Agent CLI](ARCHITECTURE.md#agent-cli)). The installer shows Rhythm's icon and a sidebar drawn from the Beat mark (`assets/branding/installer-sidebar.svg`, rendered to the committed `assets/icons/installer-sidebar.bmp`), and its pages and messages are in Korean or English by the Windows display language. The uninstaller uses the language the installer saved, or the display language after a silent install (which saves none), and never asks. The publisher in 설치된 앱 and the `CompanyName` of `rhythm.exe` and the setup is the single name in `authors` of `apps/desktop/Cargo.toml`; it is a display name only, and SmartScreen still reports an unknown publisher. The registry key that records the install folder (`HKCU\Software\github\<Product>`) keeps the name every release has used, so updates find existing installations.
- The pinned llama.cpp CPU build lives in `llama\cpu\` with its VC runtime DLLs. The installer replaces that directory on every install because ggml loads CPU-variant DLLs from there. It also removes the obsolete `llama\vulkan\` directory used by releases before 2.0.
- The app's three Microsoft VC runtime DLLs (`msvcp140.dll`, `vcruntime140.dll`, `vcruntime140_1.dll`) sit beside `rhythm.exe`. Staging copies them from the Visual Studio redistributable after signature and hash checks. Bundled notices live in `licenses\`.
- The static `scripts/installer-template.nsi` and `scripts/installer-hooks.nsh` keep the installer switches passive updates use. The app's updater passes `/P /UPDATE /R`. Before replacing files in update mode, NSIS polls Windows Restart Manager every 250 ms for up to 15 seconds so the running app can finish normal shutdown. The existing running-app check can then close the app if it still holds its executable. `/R` starts Rhythm after installation succeeds. Distribution builds produce the installer and its checksum; the NSIS compiler is the pinned NSIS 3.13 release that `scripts/stage-nsis.mjs` downloads and verifies. An in-app update on Windows has been observed only in a VM with validation installers ([Windows validation](WINDOWS_VALIDATION.md)).

## Build environment

- Windows 11 x64, and Node.js 22.12+ with npm to run the build scripts.
- Visual Studio Build Tools with x64 MSVC and the Windows 11 SDK (observed: Build Tools 17.14.44, MSVC 14.44.35207, SDK 10.0.26100.0).
- Stable Rust `x86_64-pc-windows-msvc`, 1.100+.
- The scripts download and verify pinned llama.cpp and NSIS archives on the first build that needs them.

### Project-local toolchain (optional)

`scripts/setup-windows.ps1` checks the OS, free space (at least 10 GiB on C: and 30 GiB on D:; dependencies, model weights and build outputs add more) and Node/npm, then installs Visual Studio Build Tools and Rust into a `.build-tools` folder next to the checkout (the repository must be on D:). It downloads only from Microsoft and rust-lang.org over HTTPS, checks the Visual Studio bootstrapper's Authenticode signature and the rustup SHA-256, never reboots, and stops instead of overwriting an unexpected installation. Installing Build Tools needs an administrator PowerShell. It installs no GPU tools; none are needed.

```powershell
& .\scripts\setup-windows.ps1     # once
. .\scripts\windows-env.ps1       # in every build shell; changes no persistent PATH
npm run desktop                   # the root package has no dependencies, so no npm install
```

`windows-env.ps1` sets the optional toolchain paths and exports the current PowerShell as `RHYTHM_POWERSHELL`. To use a system toolchain, put Cargo and the MSVC tools on PATH:

```powershell
$env:RHYTHM_POWERSHELL = Join-Path $PSHOME 'pwsh.exe'   # when building from PowerShell 7
npm run desktop:build
```

## Build behavior

- The desktop commands stage the VC runtime under `RHYTHM_POWERSHELL` (default `powershell.exe`) before staging llama.cpp. They keep the selected host’s execution policy and use Windows’ `System32\tar.exe` to extract ZIP files.
- `npm run desktop` copies the staged llama.cpp tree and app-local VC runtime DLLs into `target/debug/` and runs `cargo run --locked -p rhythm` (a debug build, so the validation app) with the supplied app arguments.
- `npm run desktop:build` builds `rhythm` and writes `<Product>_<version>_x64-setup.exe` and its `.sha256` to `target/release/distribution/`. `--debug` puts a debug installer in `target/debug/bundle/nsis/`. `--no-bundle` compiles the selected profile after staging without creating an installer.
- The build requires the checkout's `target/` directory and rejects `target-cpu=native` for portability in every mode, debug and dev included (macOS and Linux refuse it in release builds only).

## Embedding server

- The classifier runs the CPU build only (#178 removed the Vulkan build and the execution-mode setting).
- The server listens on 127.0.0.1 on a port the OS chooses, and every request needs a random key written for that launch only; the key file is deleted once the server is ready.

To check a real model on this PC, stage the build and run the opt-in evaluation with a model in an isolated folder (see [AI evaluation](AI_EVALUATION.md#running-evaluations)); it never touches app data.

## Restore checks

Windows restore requires a local fixed NTFS volume and refuses Cloud Files sync roots. The check calls the real Cloud Files API and accepts `0x80070186` (not under a sync root). On a PC where no sync provider (such as a signed-in OneDrive) ever registered, the Cloud Files filter has no instance on the volume and the query returns `0x80070001`; restore then lists the user's registered sync roots and proceeds only if none contains the data folder (#617). To check your own temp folder without changing anything, under Windows PowerShell 5.1 (the listing uses a Windows Runtime API that PowerShell 7 cannot load):

```powershell
. .\scripts\windows-env.ps1
& .\scripts\prepare-windows-restore-ci.ps1 -CheckOnly
```

On GitHub-hosted runners only, the script may also enable and attach the `CldFlt` filter (retrying the attach up to five times, 3 s apart, when the runner refuses it) before checking again; there it requires `0x80070186`, so CI covers that path. Restricted tokens can return access denied; any other result, or a sync-root listing that fails, refuses restore.
