import { spawnSync } from 'node:child_process';
import { cpSync, rmSync } from 'node:fs';
import { homedir } from 'node:os';
import { join, resolve } from 'node:path';
import { bundleLinux, RUNPATH } from './bundle-linux.mjs';
import { bundleMacos, llamaResources } from './bundle-macos.mjs';
import {
  checkBinaryIdentity, describeIdentity, hasUpdaterKeys, identityKind, packageIdentity, requireTargetDir,
  withoutUpdaterSecrets,
} from './desktop-package.mjs';
import { addRustFlags, remapFlags } from './release-common.mjs';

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
function run(command, args, { env = childEnv, envOverrides, capture = false } = {}) {
  const result = spawnSync(command, args, {
    stdio: capture ? 'pipe' : 'inherit', encoding: 'utf8', env: { ...env, ...envOverrides },
  });
  if (result.error) throw result.error;
  if (result.status !== 0) {
    const error = capture ? result.stderr.trim() : '';
    const status = result.signal ?? result.status;
    throw new Error(`${command} ${args.join(' ')} failed (${status}).${error ? '\n' + error : ''}`);
  }
  return result;
}

const mode = process.argv[2] ?? 'dev';
const args = process.argv.slice(3);
if (mode !== 'dev' && mode !== 'build') throw new Error(`Unknown ${host.name} desktop mode: ` + mode);
if (mode === 'build') {
  const unknown = args.find((arg) => arg !== '--debug' && arg !== '--no-bundle');
  if (unknown !== undefined) throw new Error(`Unknown ${host.name} build flag: ` + unknown);
}

const release = mode === 'build' && !args.includes('--debug');
const bundle = mode === 'build' && !args.includes('--no-bundle');
const expectedTargetDir = resolve('target');
// Invalidate the previous result even if preflight or staging fails.
const distribution = release && bundle ? join(expectedTargetDir, 'release', 'distribution') : undefined;
if (distribution) rmSync(distribution, { recursive: true, force: true });
const updaterEnv = distribution && hasUpdaterKeys(process.env) ? process.env : undefined;
// Cargo reads the same switch from this environment (build.rs).
const kind = identityKind(release, process.env);

const rust = spawnSync('rustc', ['-vV'], { encoding: 'utf8', env: childEnv });
if (rust.status !== 0) {
  throw new Error('Rust toolchain not found. Install Rust and put cargo/rustc on PATH.');
}
if (rust.stdout.match(/^host: (.+)$/m)?.[1].trim() !== host.triple) {
  throw new Error(host.wrongHost);
}

const metadata = run('cargo', ['metadata', '--no-deps', '--format-version', '1', '--locked'], { capture: true });
const { target_directory: targetDir, packages } = JSON.parse(metadata.stdout);
requireTargetDir(targetDir, expectedTargetDir, host.name);
const identity = packageIdentity(packages, kind);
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
  // The most specific remaps come last, since the last matching remap wins.
  const home = homedir();
  // The AppImage's app finds its bundled libraries in usr/lib.
  const buildEnv = linuxBundle ? addRustFlags(childEnv, ['-C', `link-arg=-Wl,-rpath,${RUNPATH}`]) : childEnv;
  const env = release ? remapFlags(buildEnv, [
    [home, '/home'],
    [childEnv.CARGO_HOME ?? join(home, '.cargo'), '/cargo'],
    [resolve('.'), '/rhythm'],
  ]) : buildEnv;
  run('cargo', ['build', '--locked', ...(release ? ['--release'] : []), '-p', 'rhythm'], { env });
  const profileDir = join(targetDir, release ? 'release' : 'debug');
  checkBinaryIdentity(join(profileDir, 'rhythm'), identity);
  if (linuxBundle) {
    bundleLinux(profileDir, identity, { distribution, updaterEnv, run, tools: join(targetDir, 'appimage-tools') });
  } else if (bundle) {
    bundleMacos(profileDir, identity, { distribution, updaterEnv, run });
  }
}
