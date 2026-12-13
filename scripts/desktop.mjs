import { spawnSync } from 'node:child_process';
import { cpSync, rmSync } from 'node:fs';
import { homedir } from 'node:os';
import { join, resolve } from 'node:path';
import { bundleLinux, RUNPATH } from './bundle-linux.mjs';
import { bundleMacos } from './bundle-macos.mjs';
import {
  cargoIdentity, checkBinaryIdentity, commandRunner, describeIdentity, desktopArgs, hasUpdaterKeys, identityKind,
  llamaResources, refuseNativeCpu, withoutUpdaterSecrets,
} from './desktop-package.mjs';
import { addRustFlags, builderRemaps } from './release-common.mjs';

if (process.platform === 'win32') {
  const { desktop } = await import('./desktop-windows.mjs');
  await desktop();
  process.exit(0);
}
// The Rust host each POSIX platform builds on. Linux (#647) builds an
// AppImage.
const hosts = {
  darwin: { name: 'macOS', triple: 'aarch64-apple-darwin', wrongHost: 'Rhythm macOS builds require Apple Silicon (aarch64-apple-darwin).' },
  linux: { name: 'Linux', triple: 'x86_64-unknown-linux-gnu', wrongHost: 'Rhythm Linux builds require x86_64 (x86_64-unknown-linux-gnu).' },
};
const host = hosts[process.platform];
if (!host) {
  throw new Error('Rhythm desktop builds support macOS, Windows 11 x64 and Linux x86_64.');
}

const childEnv = withoutUpdaterSecrets(process.env);
const run = commandRunner({ env: childEnv });
const { mode, rest: args, release, bundle } = desktopArgs(process.argv.slice(2), host.name);
const expectedTargetDir = resolve('target');
// Invalidate the previous result even if preflight or staging fails.
const distribution = release && bundle ? join(expectedTargetDir, 'release', 'distribution') : undefined;
if (distribution) rmSync(distribution, { recursive: true, force: true });
const updaterEnv = distribution && hasUpdaterKeys(process.env) ? process.env : undefined;
// Cargo reads the same switch from this environment (build.rs).
const kind = identityKind(release, process.env);
if (release) refuseNativeCpu(process.env, host.triple, host.name);

const rust = spawnSync('rustc', ['-vV'], { encoding: 'utf8', env: childEnv });
if (rust.status !== 0) {
  throw new Error('Rust toolchain not found. Install Rust and put cargo/rustc on PATH.');
}
if (rust.stdout.match(/^host: (.+)$/m)?.[1].trim() !== host.triple) {
  throw new Error(host.wrongHost);
}

const { targetDir, identity } = cargoIdentity(run, expectedTargetDir, host.name, kind);
console.log(describeIdentity(identity));
run(process.execPath, [join('scripts', 'stage-llama.mjs')]);
const linuxBundle = bundle && process.platform === 'linux';
if (linuxBundle) run(process.execPath, [join('scripts', 'stage-appimage-tools.mjs')]);
if (mode === 'dev') {
  const llama = join(targetDir, 'debug', 'llama');
  rmSync(llama, { recursive: true, force: true });
  cpSync(llamaResources, llama, { recursive: true, verbatimSymlinks: true });
  run('cargo', ['run', '--locked', '-p', 'rhythm', '--', ...args]);
} else {
  // The AppImage's app finds its bundled libraries in usr/lib.
  const buildEnv = linuxBundle ? addRustFlags(childEnv, ['-C', `link-arg=-Wl,-rpath,${RUNPATH}`]) : childEnv;
  const env = release ? builderRemaps(buildEnv, { home: homedir(), checkout: resolve('.'), root: '/' }) : buildEnv;
  run('cargo', ['build', '--locked', ...(release ? ['--release'] : []), '-p', 'rhythm'], { env });
  const profileDir = join(targetDir, release ? 'release' : 'debug');
  checkBinaryIdentity(join(profileDir, 'rhythm'), identity);
  if (linuxBundle) {
    bundleLinux(profileDir, identity, { distribution, updaterEnv, run, tools: join(targetDir, 'appimage-tools') });
  } else if (bundle) {
    bundleMacos(profileDir, identity, { distribution, updaterEnv, run });
  }
}
