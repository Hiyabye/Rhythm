// Builds the Linux AppImage (#647) from the compiled app: an AppDir with the
// app, its resources and the libraries it may not find on the user's system,
// packed by the pinned appimagetool (scripts/stage-appimage-tools.mjs).
import { chmodSync, copyFileSync, cpSync, mkdirSync, readdirSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { llamaResources } from './bundle-macos.mjs';
import { linuxLicenses } from './licenses.mjs';
import { publishDistribution } from './release-common.mjs';
import { signUpdateFile } from './sign-update.mjs';

// Where the app finds its resources beside `usr/bin/rhythm`
// (`rhythm_core::paths::resource_dir_from`).
export const RESOURCES = join('usr', 'share', 'rhythm');

// The app links against `usr/lib` through this run path, which only package
// builds compile in.
export const RUNPATH = '$ORIGIN/../lib';

// The libraries bundled for the app and for llama-server. OpenSSL is often a
// different major version, or missing, on the user's system. llama-server
// runs in its own process, so it alone also gets the C++ and OpenMP runtimes
// it was built against; the GPUI process keeps the system's, which its GPU
// drivers may need newer than ours. Everything else (glibc, GL/EGL/Vulkan,
// Wayland, X11, fontconfig, freetype) must come from the system.
const APP_LIBRARIES = /^lib(?:ssl|crypto)\.so\.\d+$/;
const LLAMA_LIBRARIES = /^(?:lib(?:ssl|crypto)\.so\.\d+|libgomp\.so\.1|libstdc\+\+\.so\.6)$/;

// The libraries `ldd` resolves for `files` whose names match `wanted`, as
// name → path on the build system. A wanted library ldd cannot find fails the
// build rather than shipping an image that cannot start.
function systemLibraries(files, wanted, run) {
  const found = new Map();
  for (const file of files) {
    const output = run('ldd', [file], { capture: true }).stdout;
    for (const [, name, path] of output.matchAll(/^\s*(\S+) => (.+?)(?: \(0x[\da-f]+\))?$/gm)) {
      if (!wanted.test(name)) continue;
      if (!path.startsWith('/')) throw new Error(`${name}, needed by ${file}, is not installed on this system.`);
      found.set(name, path);
    }
  }
  return found;
}

function desktopEntry({ identifier, productName, version }) {
  return [
    '[Desktop Entry]',
    'Type=Application',
    'Name=' + productName,
    'Exec=rhythm',
    'Icon=' + identifier,
    'Categories=Education;Office;',
    // GNOME matches windows to this file by the Wayland app_id and the X11
    // WM_CLASS, both the identifier (`main.rs::window_app_id`).
    'StartupWMClass=' + identifier,
    'Terminal=false',
    'X-AppImage-Version=' + version,
    '',
  ].join('\n');
}

export function bundleLinux(profileDir, identity, { distribution, updaterEnv, run, tools }) {
  const bundle = join(profileDir, 'bundle');
  rmSync(bundle, { recursive: true, force: true });
  const { identifier, productName, version } = identity;
  const appDir = join(bundle, 'appimage', productName + '.AppDir');
  const executables = join(appDir, 'usr', 'bin');
  const libraries = join(appDir, 'usr', 'lib');
  const resources = join(appDir, RESOURCES);
  const llama = join(resources, 'llama');

  mkdirSync(executables, { recursive: true });
  mkdirSync(libraries, { recursive: true });
  const app = join(executables, 'rhythm');
  copyFileSync(join(profileDir, 'rhythm'), app);
  chmodSync(app, 0o755);
  // The runtime starts AppRun; the kernel resolves the link, so the app's
  // own path stays `usr/bin/rhythm`.
  symlinkSync(join('usr', 'bin', 'rhythm'), join(appDir, 'AppRun'));

  mkdirSync(join(resources, 'licenses'), { recursive: true });
  for (const [name, source] of linuxLicenses) copyFileSync(source, join(resources, 'licenses', name));
  cpSync(llamaResources, llama, { recursive: true, verbatimSymlinks: true });

  for (const [name, path] of systemLibraries([app], APP_LIBRARIES, run)) {
    copyFileSync(path, join(libraries, name));
  }
  // Each llama.cpp variant loads its libraries from its own folder ($ORIGIN).
  for (const variant of readdirSync(llama)) {
    const folder = join(llama, variant);
    const files = readdirSync(folder).filter((name) => name === 'llama-server' || /\.so(?:\.\d+)*$/.test(name))
      .map((name) => join(folder, name));
    for (const [name, path] of systemLibraries(files, LLAMA_LIBRARIES, run)) {
      copyFileSync(path, join(folder, name));
    }
  }

  writeFileSync(join(appDir, identifier + '.desktop'), desktopEntry(identity));
  copyFileSync(join('assets', 'icons', '256x256.png'), join(appDir, identifier + '.png'));
  symlinkSync(identifier + '.png', join(appDir, '.DirIcon'));
  for (const size of ['256x256', '512x512']) {
    const icons = join(appDir, 'usr', 'share', 'icons', 'hicolor', size, 'apps');
    mkdirSync(icons, { recursive: true });
    copyFileSync(join('assets', 'icons', size + '.png'), join(icons, identifier + '.png'));
  }

  const name = productName + '_' + version + '_x86_64.AppImage';
  const image = join(bundle, 'appimage', name);
  // Without FUSE (CI runners have none) the tool unpacks itself to run.
  run(join(tools, 'appimagetool'), ['--no-appstream', '--runtime-file', join(tools, 'runtime'), appDir, image],
    { envOverrides: { APPIMAGE_EXTRACT_AND_RUN: '1', ARCH: 'x86_64' } });
  if (!distribution) return;

  // The updater package is the AppImage itself, signed.
  publishDistribution(distribution, image, name, (_pending, published) => {
    if (!updaterEnv) return [];
    signUpdateFile(published, version, updaterEnv);
    return [name + '.sig'];
  });
}
