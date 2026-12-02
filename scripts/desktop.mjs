import { spawnSync } from 'node:child_process';
import { cpSync, rmSync } from 'node:fs';
import { homedir } from 'node:os';
import { join, resolve } from 'node:path';
import { bundleMacos, llamaResources } from './bundle-macos.mjs';
import { remapFlags } from './release-common.mjs';

if (process.platform === 'win32') {
  const { desktop } = await import('./desktop-windows.mjs');
  desktop();
  process.exit(0);
}
if (process.platform !== 'darwin') {
  throw new Error('Rhythm desktop builds support macOS and Windows 11 x64.');
}

function run(command, args, { env = process.env, capture = false } = {}) {
  const result = spawnSync(command, args, { stdio: capture ? 'pipe' : 'inherit', encoding: 'utf8', env });
  if (result.error) throw result.error;
  if (result.status !== 0) {
    const error = capture ? result.stderr.trim() : '';
    const status = result.signal ?? result.status;
    throw new Error(`${command} ${args.join(' ')} failed (${status}).${error ? '\n' + error : ''}`);
  }
  return result;
}

function packageIdentity(packages) {
  const pkg = packages.find(({ name }) => name === 'rhythm-desktop');
  const { identifier, 'product-name': productName } = pkg?.metadata?.rhythm ?? {};
  if (typeof identifier !== 'string' || !/^[a-zA-Z0-9.-]+$/.test(identifier)
      || typeof productName !== 'string' || !productName.trim() || /[/\\:\u0000-\u001f]/.test(productName)) {
    throw new Error('Invalid rhythm-desktop package.metadata.rhythm identifier or product-name.');
  }
  const production = identifier === 'io.github.hiyabye.rhythm';
  if ((production && productName !== 'Rhythm') || (!production && /^rhythm(?:$|_)/i.test(productName))) {
    throw new Error('Only the production identifier io.github.hiyabye.rhythm can use product names equal to Rhythm or starting with Rhythm_, and it must use Rhythm.');
  }
  return { identifier, productName, version: pkg.version };
}

const mode = process.argv[2] ?? 'dev';
const args = process.argv.slice(3);
if (mode !== 'dev' && mode !== 'build') throw new Error('Unknown macOS desktop mode: ' + mode);
if (mode === 'build') {
  const unknown = args.find((arg) => arg !== '--debug' && arg !== '--no-bundle');
  if (unknown !== undefined) throw new Error('Unknown macOS build flag: ' + unknown);
}

const release = mode === 'build' && !args.includes('--debug');
const bundle = mode === 'build' && !args.includes('--no-bundle');
const expectedTargetDir = resolve('target');
// Invalidate the previous result even if preflight or staging fails.
const distribution = release && bundle ? join(expectedTargetDir, 'release', 'distribution') : undefined;
if (distribution) rmSync(distribution, { recursive: true, force: true });
if (distribution && (process.env.TAURI_SIGNING_PRIVATE_KEY || process.env.RHYTHM_UPDATER_PUBKEY)) {
  throw new Error('GPUI updater packages come with #355. Unset TAURI_SIGNING_PRIVATE_KEY and RHYTHM_UPDATER_PUBKEY for a local distribution build.');
}

const rust = spawnSync('rustc', ['-vV'], { encoding: 'utf8' });
if (rust.status !== 0) {
  throw new Error('Rust toolchain not found. Install Rust and put cargo/rustc on PATH.');
}
if (rust.stdout.match(/^host: (.+)$/m)?.[1].trim() !== 'aarch64-apple-darwin') {
  throw new Error('Rhythm macOS builds require Apple Silicon (aarch64-apple-darwin).');
}

const metadata = run('cargo', ['metadata', '--no-deps', '--format-version', '1', '--locked'], { capture: true });
const { target_directory: targetDir, packages } = JSON.parse(metadata.stdout);
if (resolve(targetDir) !== expectedTargetDir) {
  throw new Error(`macOS desktop builds require Cargo's target directory to be ${expectedTargetDir}. Cargo reports ${targetDir}.`);
}
const identity = bundle ? packageIdentity(packages) : undefined;
run(process.execPath, [join('scripts', 'stage-llama.mjs')]);
if (mode === 'dev') {
  const llama = join(targetDir, 'debug', 'llama');
  rmSync(llama, { recursive: true, force: true });
  cpSync(llamaResources, llama, { recursive: true, verbatimSymlinks: true });
  run('cargo', ['run', '--locked', '-p', 'rhythm-desktop', '--', ...args]);
} else {
  // The most specific remaps come last, since the last matching remap wins.
  const home = homedir();
  const env = release ? remapFlags(process.env, [
    [home, '/home'],
    [process.env.CARGO_HOME ?? join(home, '.cargo'), '/cargo'],
    [resolve('.'), '/rhythm'],
  ]) : process.env;
  run('cargo', ['build', '--locked', ...(release ? ['--release'] : []), '-p', 'rhythm-desktop'], { env });
  if (bundle) bundleMacos(join(targetDir, release ? 'release' : 'debug'), identity, { distribution, run });
}
