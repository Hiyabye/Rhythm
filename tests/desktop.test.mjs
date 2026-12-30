import { test } from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, readlinkSync, realpathSync, rmSync, statSync, writeFileSync } from 'node:fs';
import { homedir, tmpdir } from 'node:os';
import { join } from 'node:path';
import { commandRunner } from '../scripts/desktop-package.mjs';
import { verifyArtifact } from '../scripts/verify-update.mjs';
import { signingEnv } from './fixtures/updater-signing/fixture.mjs';

const script = new URL('../scripts/desktop.mjs', import.meta.url).href;
const repoFile = (path) => new URL('../' + path, import.meta.url);
const production = 'io.github.hiyabye.rhythm';
const identifier = production + '.gpui.validation';
const identities = {
  production: { identifier: production, 'product-name': 'Rhythm' },
  validation: { identifier, 'product-name': 'Rhythm Validation' },
};
// A release build without the switch is the production app.
const productName = 'Rhythm';
const version = '9.8.7';
const appName = productName + '.app';
const image = productName + '_' + version + '_aarch64.dmg';
const validationApp = 'Rhythm Validation.app';
const distribution = join('target', 'release', 'distribution');
const options = { skip: process.platform === 'win32' ? 'POSIX command stubs' : false };

function build(t, {
  platform = 'darwin', rustHost = 'aarch64-apple-darwin', args = ['build'],
  env: extraEnv = {}, stageStatus = 0, signatureFlags = 'adhoc,runtime',
  metadata = identities, target = 'target', failAt, setup, binaryIdentifier,
} = {}) {
  const root = mkdtempSync(join(tmpdir(), 'rhythm-desktop-test-'));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  mkdirSync(join(root, 'bin'));
  mkdirSync(join(root, 'scripts'));
  mkdirSync(join(root, 'assets', 'icons'), { recursive: true });
  writeFileSync(join(root, 'assets', 'icons', 'icon.icns'), 'app-icon');
  for (const size of ['256x256', '512x512']) writeFileSync(join(root, 'assets', 'icons', size + '.png'), 'icon-' + size);
  // The libraries the ldd stub resolves on the "build system".
  mkdirSync(join(root, 'system-lib'));
  for (const name of ['libssl.so.3', 'libcrypto.so.3', 'libgomp.so.1', 'libstdc++.so.6', 'libgcc_s.so.1']) {
    writeFileSync(join(root, 'system-lib', name), 'system ' + name);
  }
  cpSync(repoFile('LICENSE'), join(root, 'LICENSE'));
  cpSync(repoFile('assets/licenses'), join(root, 'assets', 'licenses'), { recursive: true });
  setup?.(root);

  writeFileSync(join(root, 'scripts/stage-llama.mjs'), String.raw`
import { appendFileSync, existsSync, mkdirSync, symlinkSync, writeFileSync } from 'node:fs';
const staleDistribution = existsSync('target/release/distribution');
const hasPrivateEnv = Object.keys(process.env).some((name) => /^(RHYTHM_UPDATER|TAURI_SIGNING)_PRIVATE_KEY(_PASSWORD)?$/i.test(name));
appendFileSync(process.env.TEST_LOG, JSON.stringify({ command: 'stage-llama', staleDistribution, hasPrivateEnv }) + '\n');
if (process.env.TEST_STAGE_STATUS !== '0') process.exit(Number(process.env.TEST_STAGE_STATUS));
const metal = 'apps/desktop/binaries/llama/metal';
mkdirSync(metal, { recursive: true });
writeFileSync(metal + '/llama-server', 'staged-llama', { mode: 0o755 });
writeFileSync(metal + '/libllama.1.dylib', 'staged-library');
symlinkSync('libllama.1.dylib', metal + '/libllama.dylib');
`);
  writeFileSync(join(root, 'scripts/stage-appimage-tools.mjs'), String.raw`
import { appendFileSync, mkdirSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
appendFileSync(process.env.TEST_LOG, JSON.stringify({ command: 'stage-appimage-tools' }) + '\n');
mkdirSync('target/appimage-tools', { recursive: true });
writeFileSync('target/appimage-tools/runtime', 'pinned-runtime');
writeFileSync('target/appimage-tools/appimagetool',
  '#!/bin/sh\nexec "' + process.execPath + '" "' + join(process.cwd(), 'mock.mjs') + '" "$0" "$@"\n', { mode: 0o755 });
`);
  const source = join(root, 'mock.mjs');
  writeFileSync(source, String.raw`
import assert from 'node:assert/strict';
import { appendFileSync, cpSync, existsSync, mkdirSync, readlinkSync, writeFileSync } from 'node:fs';
import { basename, join } from 'node:path';
const [path, ...args] = process.argv.slice(2);
const command = basename(path);
const hasPrivateEnv = Object.keys(process.env).some((name) => /^(RHYTHM_UPDATER|TAURI_SIGNING)_PRIVATE_KEY(_PASSWORD)?$/i.test(name));
appendFileSync(process.env.TEST_LOG, JSON.stringify({
  command, args, flags: process.env.CARGO_ENCODED_RUSTFLAGS, hasPrivateEnv,
  hasPublicKey: Boolean(process.env.RHYTHM_UPDATER_PUBKEY), validationSwitch: process.env.RHYTHM_VALIDATION_BUILD,
}) + '\n');
if (command === 'rustc') console.log('host: ' + process.env.TEST_RUST_HOST);
if (command === 'cargo' && args[0] === 'metadata') console.log(process.env.TEST_METADATA);
if (command === 'cargo' && args[0] === 'build') {
  if (process.env.TEST_FAIL_AT === 'compile') process.exit(17);
  const profile = args.includes('--release') ? 'release' : 'debug';
  const output = join('target', profile);
  mkdirSync(output, { recursive: true });
  // Like build.rs: only a release build without debug assertions or the
  // switch compiles the production identity in.
  const validation = !args.includes('--release') || process.env.RHYTHM_VALIDATION_BUILD === '1'
    || process.env.CARGO_PROFILE_RELEASE_DEBUG_ASSERTIONS === 'true';
  const compiled = process.env.TEST_BINARY_IDENTIFIER || JSON.parse(process.env.TEST_METADATA)
    .packages.find(({ name }) => name === 'rhythm').metadata.rhythm[validation ? 'validation' : 'production'].identifier;
  writeFileSync(join(output, 'rhythm'), 'cargo-binary ' + compiled, { mode: 0o755 });
}
if (command === 'ldd') {
  // The app needs OpenSSL; llama.cpp also needs the C++ and OpenMP runtimes.
  const missing = process.env.TEST_FAIL_AT === 'missing-library' ? 'libssl.so.3' : '';
  const names = basename(args[0]) === 'rhythm' ? ['libssl.so.3', 'libcrypto.so.3', 'libgcc_s.so.1']
    : ['libssl.so.3', 'libcrypto.so.3', 'libgomp.so.1', 'libstdc++.so.6', 'libgcc_s.so.1'];
  console.log('\tlinux-vdso.so.1 (0x00007ffd5a1f2000)');
  for (const name of names) {
    console.log('\t' + name + ' => ' + (name === missing ? 'not found' : join(process.cwd(), 'system-lib', name) + ' (0x00007f3dbc3a9000)'));
  }
  console.log('\tlibc.so.6 => /usr/lib/libc.so.6 (0x00007f3dbb400000)');
}
if (command === 'appimagetool') {
  assert.deepEqual([process.env.APPIMAGE_EXTRACT_AND_RUN, process.env.ARCH], ['1', 'x86_64']);
  assert.ok(existsSync(join(args.at(-2), 'usr/bin/rhythm')));
  writeFileSync(args.at(-1), 'final-appimage');
}
if (command === 'codesign' && args[0] === '-dvv') {
  console.error('CodeDirectory v=20500 flags=0x10002(' + process.env.TEST_SIGNATURE_FLAGS + ') hashes=3');
}
if (command === 'ditto') cpSync(args[0], args[1], { recursive: true, verbatimSymlinks: true });
if (command === 'hdiutil') {
  const stage = args[args.indexOf('-srcfolder') + 1];
  assert.equal(readlinkSync(join(stage, 'Applications')), '/Applications');
  assert.ok(existsSync(join(stage, args[args.indexOf('-volname') + 1] + '.app/Contents/MacOS/rhythm')));
  writeFileSync(args.at(-1), 'final-dmg');
  if (process.env.TEST_FAIL_AT === 'dmg') process.exit(18);
}
if (command === 'tar') {
  if (args[0] === '-tvzf') {
    assert.ok(existsSync(args[1]));
    console.log(process.env.TEST_FAIL_AT === 'hardlink'
      ? 'hrwxr-xr-x  0 owner group 0 Jan 1 12:00 App.app/hard link to App.app/original'
      : '-rwxr-xr-x  0 owner group 1 Jan 1 12:00 App.app/original');
    process.exit(0);
  }
  assert.equal(process.env.COPYFILE_DISABLE, '1');
  const [metadata, xattrs, acls, flags, create, archive, cd, dir, end, app] = args;
  assert.deepEqual([metadata, xattrs, acls, flags, create, cd, end],
    ['--no-mac-metadata', '--no-xattrs', '--no-acls', '--no-fflags', '-czf', '-C', '--']);
  assert.ok(existsSync(join(dir, app, 'Contents/MacOS/rhythm')));
  writeFileSync(archive, 'stubbed tar archive bytes');
}
`);
  for (const command of ['cargo', 'rustc', 'plutil', 'codesign', 'ditto', 'hdiutil', 'tar', 'ldd']) {
    writeFileSync(join(root, 'bin', command), `#!/bin/sh\nexec "${process.execPath}" "${source}" "$0" "$@"\n`, { mode: 0o755 });
  }
  const pkg = { name: 'rhythm', version, authors: ['Hiyabye'], metadata: { rhythm: metadata } };
  const inherited = { ...process.env };
  delete inherited.RHYTHM_VALIDATION_BUILD;
  const env = {
    ...inherited,
    RHYTHM_UPDATER_PRIVATE_KEY: '', RHYTHM_UPDATER_PRIVATE_KEY_PASSWORD: '', RHYTHM_UPDATER_PUBKEY: '', CARGO_TARGET_DIR: '',
    ...extraEnv,
    PATH: join(root, 'bin') + ':' + process.env.PATH,
    TEST_LOG: join(root, 'calls'),
    TEST_RUST_HOST: rustHost,
    TEST_STAGE_STATUS: String(stageStatus),
    TEST_SIGNATURE_FLAGS: signatureFlags,
    TEST_FAIL_AT: failAt ?? '',
    TEST_BINARY_IDENTIFIER: binaryIdentifier ?? '',
    TEST_METADATA: JSON.stringify({
      target_directory: realpathSync(root) + '/' + target,
      packages: [{ name: 'rhythm-core', version: '2.4.1' }, pkg],
    }),
  };
  const result = spawnSync(process.execPath, ['--input-type=module', '-e', `
    import fs from 'node:fs';
    import { syncBuiltinESMExports } from 'node:module';
    if (process.env.TEST_FAIL_AT === 'checksum') {
      const writeFileSync = fs.writeFileSync;
      fs.writeFileSync = (path, ...args) => {
        if (String(path).endsWith('.sha256')) throw new Error('stubbed checksum write failure');
        return writeFileSync(path, ...args);
      };
      syncBuiltinESMExports();
    }
    Object.defineProperty(process, 'platform', { value: ${JSON.stringify(platform)} });
    process.argv = [process.execPath, 'desktop.mjs', ...${JSON.stringify(args)}];
    await import(${JSON.stringify(script)});
  `], { cwd: root, env, encoding: 'utf8' });
  const calls = existsSync(env.TEST_LOG) ? readFileSync(env.TEST_LOG, 'utf8').trim().split('\n').map(JSON.parse) : [];
  return { ...result, root, calls, commands: calls.map(({ command }) => command) };
}

test('rejects unsupported hosts before staging or Cargo', options, (t) => {
  const freebsd = build(t, { platform: 'freebsd' });
  assert.notEqual(freebsd.status, 0);
  assert.match(freebsd.stderr, /support macOS, Windows 11 x64 and Linux x86_64/);
  assert.deepEqual(freebsd.commands, []);
  const arm = build(t, { platform: 'linux', rustHost: 'aarch64-unknown-linux-gnu', args: ['dev'] });
  assert.notEqual(arm.status, 0);
  assert.match(arm.stderr, /Linux builds require x86_64/);
  assert.deepEqual(arm.commands, ['rustc']);
  const intel = build(t, { rustHost: 'x86_64-apple-darwin' });
  assert.notEqual(intel.status, 0);
  assert.match(intel.stderr, /require Apple Silicon/);
  assert.deepEqual(intel.commands, ['rustc']);
});

test('release builds refuse target-cpu=native before any command, on macOS and Linux', options, (t) => {
  for (const [platform, rustHost, name, triple] of [
    ['darwin', 'aarch64-apple-darwin', 'macOS', 'AARCH64_APPLE_DARWIN'],
    ['linux', 'x86_64-unknown-linux-gnu', 'Linux', 'X86_64_UNKNOWN_LINUX_GNU'],
  ]) {
    const sources = [['RUSTFLAGS', '-C target-cpu=native'], ['CARGO_ENCODED_RUSTFLAGS', '-C\x1ftarget-cpu=native'],
      ['CARGO_BUILD_RUSTFLAGS', '-Ctarget-cpu = native'], [`CARGO_TARGET_${triple}_RUSTFLAGS`, '-C target-cpu=native']];
    for (const [key, value] of sources) {
      for (const args of [['build'], ['build', '--no-bundle']]) {
        const result = build(t, { platform, rustHost, args, env: { [key]: value } });
        assert.notEqual(result.status, 0, key);
        assert.match(result.stderr, new RegExp(`Portable ${name} releases cannot use target-cpu=native`), key);
        assert.deepEqual(result.commands, [], key);
      }
    }
    // Debug and dev builds stay on this machine, so they may tune for it.
    for (const args of [['dev'], ['build', '--debug', '--no-bundle']]) {
      const local = build(t, { platform, rustHost, args, env: { RUSTFLAGS: '-C target-cpu=native' } });
      assert.equal(local.status, 0, local.stderr);
    }
    // Another target's flags are not this build's.
    const other = build(t, { platform, rustHost, args: ['build', '--no-bundle'],
      env: { CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS: '-C target-cpu=native' } });
    assert.equal(other.status, 0, other.stderr);
  }
});

test('reads Cargo metadata, then stages llama.cpp before compiling', options, (t) => {
  const result = build(t);
  assert.equal(result.status, 0, result.stderr);
  assert.deepEqual(result.commands.slice(0, 4), ['rustc', 'cargo', 'stage-llama', 'cargo']);
  assert.deepEqual(result.calls[1].args, ['metadata', '--no-deps', '--format-version', '1', '--locked']);
  assert.deepEqual(result.calls[3].args, ['build', '--locked', '--release', '-p', 'rhythm']);
});

test('staging failure prevents compilation', options, (t) => {
  const result = build(t, { stageStatus: 23 });
  assert.notEqual(result.status, 0);
  assert.deepEqual(result.commands, ['rustc', 'cargo', 'stage-llama']);
});

test('refuses a nondefault target reported by Cargo before staging in every mode', options, (t) => {
  for (const args of [['dev'], ['build'], ['build', '--debug'], ['build', '--no-bundle']]) {
    const result = build(t, { args, target: 'custom-target' });
    assert.notEqual(result.status, 0);
    assert.match(result.stderr, /require Cargo's target directory to be .*target\. Cargo reports .*custom-target/);
    assert.deepEqual(result.commands, ['rustc', 'cargo']);
    assert.deepEqual(result.calls[1].args, ['metadata', '--no-deps', '--format-version', '1', '--locked']);
  }
});

test('accepts an equivalent spelling of the checkout target reported by Cargo', options, (t) => {
  const result = build(t, { args: ['build', '--no-bundle'], target: './target/' });
  assert.equal(result.status, 0, result.stderr);
  assert.deepEqual(result.commands, ['rustc', 'cargo', 'stage-llama', 'cargo']);
});

test('only release compilation adds builder path remaps', options, (t) => {
  const cargoHome = join(tmpdir(), 'custom cargo home');
  const env = { CARGO_ENCODED_RUSTFLAGS: '-C\x1fopt-level=2', CARGO_HOME: cargoHome };
  const release = build(t, { args: ['build', '--no-bundle'], env });
  assert.equal(release.status, 0, release.stderr);
  assert.deepEqual(release.calls.at(-1).flags.split('\x1f'), [
    '-C', 'opt-level=2', '--remap-path-prefix=' + homedir() + '=/home',
    '--remap-path-prefix=' + cargoHome + '=/cargo', '--remap-path-prefix=' + realpathSync(release.root) + '=/rhythm',
  ]);

  const debug = build(t, { args: ['build', '--debug', '--no-bundle'], env });
  assert.equal(debug.status, 0, debug.stderr);
  assert.equal(debug.calls.at(-1).flags, env.CARGO_ENCODED_RUSTFLAGS);
});

test('rejects former Tauri flags before staging', options, (t) => {
  for (const flag of ['--bundles', '--config', '-b']) {
    const result = build(t, { args: ['build', flag] });
    assert.notEqual(result.status, 0);
    assert.ok(result.stderr.includes('Unknown macOS build flag: ' + flag));
    assert.deepEqual(result.commands, []);
  }
});

test('a distribution requires both updater keys or neither before staging', options, (t) => {
  for (const key of ['RHYTHM_UPDATER_PRIVATE_KEY', 'RHYTHM_UPDATER_PUBKEY']) {
    const result = build(t, { env: { [key]: 'disposable' } });
    assert.notEqual(result.status, 0);
    assert.match(result.stderr, /Set both RHYTHM_UPDATER_PRIVATE_KEY and RHYTHM_UPDATER_PUBKEY/);
    assert.deepEqual(result.commands, []);
  }
});

test('a keyed distribution publishes the signed app archive beside the DMG and checksum', options, (t) => {
  // An old secret name a developer shell may still export stays out too.
  const result = build(t, { env: { ...signingEnv, TAURI_SIGNING_PRIVATE_KEY: 'old name' } });
  assert.equal(result.status, 0, result.stderr);
  assert.deepEqual(result.calls.filter(({ hasPrivateEnv }) => hasPrivateEnv).map(({ command }) => command), []);
  assert.equal(result.calls.findLast(({ command }) => command === 'cargo').hasPublicKey, true);
  const output = join(result.root, distribution);
  const fileName = appName + '.tar.gz';
  assert.deepEqual(readdirSync(output).sort(), [fileName, fileName + '.sig', image, image + '.sha256']);
  const archive = result.calls.find(({ command }) => command === 'tar').args;
  assert.deepEqual(archive.slice(-4), ['-C', join(realpathSync(result.root), 'target/release/bundle/macos'), '--', appName]);
  assert.ok(result.commands.lastIndexOf('codesign') < result.commands.indexOf('tar'));
  verifyArtifact({
    bytes: readFileSync(join(output, fileName)), fileName,
    signature: readFileSync(join(output, fileName + '.sig'), 'utf8'),
    publicKey: signingEnv.RHYTHM_UPDATER_PUBKEY, version,
  });

  const invalid = build(t, { env: { ...signingEnv, RHYTHM_UPDATER_PRIVATE_KEY_PASSWORD: 'wrong' } });
  assert.notEqual(invalid.status, 0);
  assert.match(invalid.stderr, /Check the password and key/);
  assert.ok(invalid.commands.includes('tar'));
  assert.ok(!readdirSync(join(invalid.root, 'target/release')).some((name) => name.startsWith('distribution')));
});

test('a hard link in the macOS updater archive prevents publication', options, (t) => {
  const result = build(t, { env: signingEnv, failAt: 'hardlink' });
  assert.notEqual(result.status, 0);
  assert.match(result.stderr, /Updater archive contains a hard link/);
  assert.ok(!readdirSync(join(result.root, 'target/release')).some((name) => name.startsWith('distribution')));
});

test('reserves the Rhythm name for the production identifier in both directions', options, (t) => {
  const validation = (fields) => ({ ...identities, validation: { ...identities.validation, ...fields } });
  for (const metadata of [
    validation({ 'product-name': 'Rhythm' }),
    validation({ 'product-name': 'rHYTHM' }),
    validation({ 'product-name': 'Rhythm_Test' }),
    validation({ 'product-name': 'rhythm_Test' }),
    validation({ identifier: production }),
    { ...identities, production: { identifier: production, 'product-name': 'Rhythm Validation' } },
  ]) {
    const result = build(t, { metadata });
    assert.notEqual(result.status, 0);
    assert.match(result.stderr, /Only the production identifier/);
    assert.deepEqual(result.commands, ['rustc', 'cargo']);
  }
});

test('the production table holds the production app and the validation table a .validation identifier', options, (t) => {
  for (const metadata of [
    { ...identities, production: { identifier, 'product-name': 'Rhythm Test' } },
    { ...identities, validation: { identifier: 'IO.github.hiyabye.rhythm', 'product-name': 'Rhythm Test' } },
    { ...identities, validation: { identifier: production + '.test', 'product-name': 'Rhythm Test' } },
    { production: identities.production },
  ]) {
    for (const args of [['dev'], ['build'], ['build', '--debug']]) {
      const result = build(t, { metadata, args });
      assert.notEqual(result.status, 0);
      assert.match(result.stderr, /must use io\.github\.hiyabye\.rhythm and .* ending with \.validation|Invalid rhythm package\.metadata\.rhythm\.validation/);
      assert.deepEqual(result.commands, ['rustc', 'cargo']);
    }
  }
});

test('release builds the production app; debug, dev and the switch build the validation app', options, (t) => {
  const plistOf = (root, profile, app) =>
    readFileSync(join(root, 'target', profile, 'bundle/macos', app, 'Contents/Info.plist'), 'utf8');
  const release = build(t);
  assert.equal(release.status, 0, release.stderr);
  assert.match(release.stdout, /identity: production, Rhythm \(io\.github\.hiyabye\.rhythm\)\n/);
  assert.deepEqual(readdirSync(join(release.root, distribution)).sort(), [image, image + '.sha256']);
  assert.deepEqual(readdirSync(join(release.root, 'target/release/bundle/macos')), [appName]);
  assert.match(plistOf(release.root, 'release', appName), /<key>CFBundleIdentifier<\/key>\n  <string>io\.github\.hiyabye\.rhythm<\/string>/);
  assert.equal(release.calls.findLast(({ command }) => command === 'cargo').validationSwitch, undefined);

  const switched = build(t, { env: { RHYTHM_VALIDATION_BUILD: '1' } });
  assert.equal(switched.status, 0, switched.stderr);
  assert.match(switched.stdout, /identity: validation, Rhythm Validation \(io\.github\.hiyabye\.rhythm\.gpui\.validation\)\n/);
  const validationImage = 'Rhythm Validation_' + version + '_aarch64.dmg';
  assert.deepEqual(readdirSync(join(switched.root, distribution)).sort(), [validationImage, validationImage + '.sha256']);
  assert.deepEqual(readdirSync(join(switched.root, 'target/release/bundle/macos')), [validationApp]);
  assert.match(plistOf(switched.root, 'release', validationApp), new RegExp('<string>' + identifier.replaceAll('.', '\\.') + '</string>'));
  // Cargo compiles the same identity in, so it must see the switch too.
  const cargo = switched.calls.findLast(({ command }) => command === 'cargo');
  assert.deepEqual([cargo.args, cargo.validationSwitch], [['build', '--locked', '--release', '-p', 'rhythm'], '1']);

  for (const args of [['build', '--debug'], ['dev']]) {
    const result = build(t, { args });
    assert.equal(result.status, 0, result.stderr);
    assert.match(result.stdout, /identity: validation, Rhythm Validation /, args.join(' '));
  }
});

test('an invalid validation switch is refused before staging in every mode', options, (t) => {
  for (const value of ['0', '', 'true', ' 1']) {
    for (const args of [['dev'], ['build'], ['build', '--debug'], ['build', '--no-bundle']]) {
      const result = build(t, { args, env: { RHYTHM_VALIDATION_BUILD: value } });
      assert.notEqual(result.status, 0);
      assert.match(result.stderr, /RHYTHM_VALIDATION_BUILD must be 1 or unset/);
      assert.deepEqual(result.commands, []);
    }
  }
});

test('a release build with debug assertions forced on is never shipped as production', options, (t) => {
  const result = build(t, { env: { CARGO_PROFILE_RELEASE_DEBUG_ASSERTIONS: 'true' } });
  assert.notEqual(result.status, 0);
  assert.match(result.stderr, /was not compiled with the production identity io\.github\.hiyabye\.rhythm\./);
  assert.ok(!result.commands.includes('codesign'));
  assert.ok(!existsSync(join(result.root, distribution)));
});

test('a binary compiled with the other identity is never bundled', options, (t) => {
  for (const [env, binaryIdentifier, kind] of [
    [{}, identifier, 'production'],
    [{ RHYTHM_VALIDATION_BUILD: '1' }, production, 'validation'],
  ]) {
    const result = build(t, { env, binaryIdentifier });
    assert.notEqual(result.status, 0);
    assert.match(result.stderr, new RegExp('was not compiled with the ' + kind + ' identity'));
    assert.ok(!result.commands.includes('codesign'));
    assert.ok(!existsSync(join(result.root, distribution)));
  }
});

test('release replaces stale bundles and distributes exactly the metadata-named DMG and checksum', options, (t) => {
  const result = build(t, {
    setup(root) {
      for (const path of ['bundle/macos', 'distribution']) {
        const output = join(root, 'target/release', path);
        mkdirSync(output, { recursive: true });
        writeFileSync(join(output, 'old-file'), 'old');
      }
    },
  });
  assert.equal(result.status, 0, result.stderr);
  const output = join(result.root, distribution);
  assert.deepEqual(readdirSync(output).sort(), [image, image + '.sha256']);
  assert.equal(readFileSync(join(output, image), 'utf8'), 'final-dmg');
  const digest = createHash('sha256').update(readFileSync(join(output, image))).digest('hex');
  assert.equal(readFileSync(join(output, image + '.sha256'), 'utf8'), digest + '  ' + image + '\n');
  assert.deepEqual(readdirSync(join(result.root, 'target/release/bundle')).sort(), ['dmg', 'macos']);
  assert.deepEqual(readdirSync(join(result.root, 'target/release/bundle/macos')), [appName]);
  const dmg = result.calls.find(({ command }) => command === 'hdiutil').args;
  assert.deepEqual(dmg, ['create', '-volname', productName, '-srcfolder', dmg[4],
    '-fs', 'HFS+', '-format', 'UDZO', '-ov', join(realpathSync(result.root), 'target/release/bundle/dmg', image)]);
});

test('discards a previous distribution before staging even when compilation or DMG creation fails', options, (t) => {
  for (const failAt of ['compile', 'dmg']) {
    const result = build(t, {
      failAt,
      setup(root) {
        const output = join(root, distribution);
        mkdirSync(output, { recursive: true });
        writeFileSync(join(output, 'old-file'), 'old');
      },
    });
    assert.notEqual(result.status, 0);
    assert.match(result.stderr, failAt === 'compile' ? /cargo build .*failed \(17\)/ : /hdiutil create .*failed \(18\)/);
    assert.equal(result.calls.find(({ command }) => command === 'stage-llama').staleDistribution, false, failAt);
    assert.equal(existsSync(join(result.root, distribution)), false, failAt);
  }
});

test('a checksum write failure leaves neither a distribution nor its temporary sibling', options, (t) => {
  const result = build(t, { failAt: 'checksum' });
  assert.notEqual(result.status, 0);
  assert.match(result.stderr, /stubbed checksum write failure/);
  assert.ok(!readdirSync(join(result.root, 'target/release')).some((name) => name.startsWith('distribution')));
});

test('app contains the executable, plist, icon, llama.cpp and all notices', options, (t) => {
  const result = build(t, { args: ['build', '--debug'] });
  assert.equal(result.status, 0, result.stderr);
  const contents = join(realpathSync(result.root), 'target/debug/bundle/macos', validationApp, 'Contents');
  const absolute = (...path) => join(contents, ...path);
  assert.deepEqual(readdirSync(absolute('MacOS')), ['rhythm']);
  assert.equal(readFileSync(absolute('MacOS', 'rhythm'), 'utf8'), 'cargo-binary ' + identifier);
  assert.ok(statSync(absolute('MacOS', 'rhythm')).mode & 0o100);
  assert.equal(readFileSync(absolute('Resources', 'icon.icns'), 'utf8'), 'app-icon');

  const llama = absolute('Resources', 'llama', 'metal');
  assert.equal(readFileSync(join(llama, 'llama-server'), 'utf8'), 'staged-llama');
  assert.ok(statSync(join(llama, 'llama-server')).mode & 0o100);
  assert.equal(readlinkSync(join(llama, 'libllama.dylib')), 'libllama.1.dylib');

  const expected = new Map([['Rhythm-GPL-3.0.txt', 'LICENSE']]);
  for (const name of ['Interlude-OFL.txt', 'eclass-cli-MIT.txt', 'jiff-MIT.txt',
    'encoding_rs-NOTICE.txt', 'native-tls-MIT.txt', 'hyper-tls-MIT.txt', 'tokio-native-tls-MIT.txt',
    'mac-usernotifications-MIT.txt', 'mac-usernotifications-Apache-2.0.txt',
    'tray-icon-MIT.txt', 'tray-icon-Apache-2.0.txt', 'llama.cpp-MIT.txt',
    'gpui-Apache-2.0.txt', 'gpui-component-Apache-2.0.txt', 'Lucide-ISC.txt',
    'Tauri-template-MIT.txt', 'minisign-verify-MIT.txt', 'semver-MIT.txt',
    'async-imap-MIT.txt', 'imap-proto-MIT.txt', 'chrono-LICENSE.txt', 'stop-token-MIT.txt',
    'async-channel-MIT.txt', 'event-listener-MIT.txt', 'pin-utils-MIT.txt',
    'self_cell-Apache-2.0.txt', 'thiserror-MIT.txt', 'mail-parser-MIT.txt', 'encodify-MIT.txt',
    'zstd-BSD-3-Clause.txt']) {
    expected.set(name, 'assets/licenses/' + name);
  }
  const notices = absolute('Resources', 'licenses');
  assert.deepEqual(readdirSync(notices).sort(), [...expected.keys()].sort());
  for (const [name, source] of expected) {
    assert.deepEqual(readFileSync(join(notices, name)), readFileSync(repoFile(source)), name);
  }

  const plist = readFileSync(absolute('Info.plist'), 'utf8');
  const values = Object.fromEntries([...plist.matchAll(/<key>([^<]+)<\/key>\s*(?:<string>([^<]+)<\/string>|(<true\/>))/g)]
    .map(([, key, value, enabled]) => [key, enabled ? true : value]));
  assert.deepEqual(values, {
    CFBundleDevelopmentRegion: 'English',
    CFBundleDisplayName: 'Rhythm Validation',
    CFBundleExecutable: 'rhythm',
    CFBundleIconFile: 'icon.icns',
    CFBundleIdentifier: identifier,
    CFBundleInfoDictionaryVersion: '6.0',
    CFBundleName: 'Rhythm Validation',
    CFBundlePackageType: 'APPL',
    CFBundleShortVersionString: version,
    CFBundleVersion: version,
    CSResourcesFileMapped: true,
    LSMinimumSystemVersion: '11.0',
    LSRequiresCarbon: true,
    NSHighResolutionCapable: true,
  });
  assert.deepEqual(result.calls.find(({ command }) => command === 'plutil').args, ['-lint', join(contents, 'Info.plist')]);
});

test('signs ad hoc with hardened runtime and verifies the signature before creating the DMG', options, (t) => {
  const result = build(t);
  assert.equal(result.status, 0, result.stderr);
  const app = join(realpathSync(result.root), 'target/release/bundle/macos', appName);
  assert.deepEqual(result.calls.slice(-5, -2).map(({ command, args }) => [command, ...args]), [
    ['codesign', '--force', '--sign', '-', '--options', 'runtime', app],
    ['codesign', '--verify', '--strict', '--deep', app],
    ['codesign', '-dvv', app],
  ]);
  assert.equal(result.commands.at(-1), 'hdiutil');
});

test('fails before DMG creation when the CodeDirectory flags lack hardened runtime', options, (t) => {
  const result = build(t, { signatureFlags: 'adhoc' });
  assert.notEqual(result.status, 0);
  assert.match(result.stderr, /Expected ad-hoc signing and hardened runtime/);
  assert.ok(!result.commands.includes('hdiutil'));
  assert.ok(!existsSync(join(result.root, 'target/release/distribution')));
});

test('debug bundles the app, while no-bundle compiles only, and neither distributes', options, (t) => {
  const env = { RHYTHM_UPDATER_PRIVATE_KEY: 'ignored' };
  const debug = build(t, { args: ['build', '--debug'], env });
  assert.equal(debug.status, 0, debug.stderr);
  assert.ok(existsSync(join(debug.root, 'target/debug/bundle/macos', validationApp)));
  const compile = build(t, { args: ['build', '--no-bundle'], env });
  assert.equal(compile.status, 0, compile.stderr);
  assert.deepEqual(compile.commands, ['rustc', 'cargo', 'stage-llama', 'cargo']);
  assert.ok(existsSync(join(compile.root, 'target/release/rhythm')));
  assert.ok(!existsSync(join(compile.root, 'target/release/bundle')));
  for (const { root, commands } of [debug, compile]) {
    assert.ok(!commands.includes('hdiutil'));
    for (const profile of ['debug', 'release']) {
      assert.ok(!existsSync(join(root, 'target', profile, 'distribution')));
    }
  }
});

test('dev replaces stale llama.cpp resources and forwards app args to Cargo', options, (t) => {
  const result = build(t, {
    args: ['dev', '--autostart', 'argument with spaces'],
    setup(root) {
      const llama = join(root, 'target/debug/llama');
      mkdirSync(llama, { recursive: true });
      writeFileSync(join(llama, 'stale-pin'), 'old');
    },
  });
  assert.equal(result.status, 0, result.stderr);
  assert.deepEqual(result.commands, ['rustc', 'cargo', 'stage-llama', 'cargo']);
  assert.deepEqual(result.calls.at(-1).args,
    ['run', '--locked', '-p', 'rhythm', '--', '--autostart', 'argument with spaces']);
  const llama = join(result.root, 'target/debug/llama');
  assert.deepEqual(readdirSync(llama), ['metal']);
  assert.equal(readFileSync(join(llama, 'metal/llama-server'), 'utf8'), 'staged-llama');
});

const linux = { platform: 'linux', rustHost: 'x86_64-unknown-linux-gnu' };
const linuxImage = productName + '_' + version + '_x86_64.AppImage';

test('Linux debug packs the validation app, its libraries, resources and notices into an AppImage', options, (t) => {
  const result = build(t, { ...linux, args: ['build', '--debug'] });
  assert.equal(result.status, 0, result.stderr);
  assert.deepEqual(result.commands, ['rustc', 'cargo', 'stage-llama', 'stage-appimage-tools', 'cargo', 'ldd', 'ldd', 'appimagetool']);
  // Only package builds link the app against the bundled usr/lib.
  const cargo = result.calls[4];
  assert.deepEqual(cargo.args, ['build', '--locked', '-p', 'rhythm']);
  assert.deepEqual(cargo.flags.split('\x1f'), ['-C', 'link-arg=-Wl,-rpath,$ORIGIN/../lib']);

  const bundle = join(realpathSync(result.root), 'target/debug/bundle/appimage');
  const appDir = join(bundle, 'Rhythm Validation.AppDir');
  const at = (...path) => join(appDir, ...path);
  assert.equal(readFileSync(at('usr/bin/rhythm'), 'utf8'), 'cargo-binary ' + identifier);
  assert.ok(statSync(at('usr/bin/rhythm')).mode & 0o100);
  assert.equal(readlinkSync(at('AppRun')), 'usr/bin/rhythm');
  const system = (name) => 'system ' + name;
  // OpenSSL for the app; nothing the GPU drivers share.
  assert.deepEqual(readdirSync(at('usr/lib')).sort(), ['libcrypto.so.3', 'libssl.so.3']);
  assert.equal(readFileSync(at('usr/lib/libssl.so.3'), 'utf8'), system('libssl.so.3'));
  const llama = at('usr/share/rhythm/llama/metal');
  assert.deepEqual(readdirSync(llama).sort(),
    ['libcrypto.so.3', 'libgomp.so.1', 'libllama.1.dylib', 'libllama.dylib', 'libssl.so.3', 'libstdc++.so.6', 'llama-server']);
  assert.equal(readFileSync(join(llama, 'libstdc++.so.6'), 'utf8'), system('libstdc++.so.6'));
  assert.equal(readFileSync(join(llama, 'llama-server'), 'utf8'), 'staged-llama');
  assert.deepEqual(result.calls.filter(({ command }) => command === 'ldd').map(({ args }) => args),
    [[at('usr/bin/rhythm')], [join(llama, 'llama-server')]]);

  const notices = at('usr/share/rhythm/licenses');
  const expected = ['Rhythm-GPL-3.0.txt', ...readdirSync(repoFile('assets/licenses/'))
    .filter((name) => name !== 'Microsoft-VC-Runtime-NOTICE.txt')];
  assert.deepEqual(readdirSync(notices).sort(), expected.sort());
  assert.deepEqual(readFileSync(join(notices, 'OpenSSL-Apache-2.0.txt')), readFileSync(repoFile('assets/licenses/OpenSSL-Apache-2.0.txt')));

  assert.equal(readFileSync(at(identifier + '.desktop'), 'utf8'), [
    '[Desktop Entry]', 'Type=Application', 'Name=Rhythm Validation', 'Exec=rhythm', 'Icon=' + identifier,
    'Categories=Education;Office;', 'StartupWMClass=' + identifier, 'Terminal=false', 'X-AppImage-Version=' + version, '',
  ].join('\n'));
  assert.equal(readFileSync(at(identifier + '.png'), 'utf8'), 'icon-256x256');
  assert.equal(readlinkSync(at('.DirIcon')), identifier + '.png');
  for (const size of ['256x256', '512x512']) {
    assert.equal(readFileSync(at('usr/share/icons/hicolor', size, 'apps', identifier + '.png'), 'utf8'), 'icon-' + size);
  }

  const tools = join(realpathSync(result.root), 'target/appimage-tools');
  const image = join(bundle, 'Rhythm Validation_' + version + '_x86_64.AppImage');
  assert.deepEqual(result.calls.at(-1).args, ['--no-appstream', '--runtime-file', join(tools, 'runtime'), appDir, image]);
  assert.equal(readFileSync(image, 'utf8'), 'final-appimage');
  assert.ok(!existsSync(join(result.root, distribution)));
});

test('a keyed Linux release distributes the signed AppImage and its checksum', options, (t) => {
  const result = build(t, { ...linux, env: signingEnv });
  assert.equal(result.status, 0, result.stderr);
  assert.deepEqual(result.calls.filter(({ hasPrivateEnv }) => hasPrivateEnv).map(({ command }) => command), []);
  assert.equal(result.calls.findLast(({ command }) => command === 'cargo').hasPublicKey, true);
  assert.deepEqual(result.calls.findLast(({ command }) => command === 'cargo').flags.split('\x1f').slice(0, 2),
    ['-C', 'link-arg=-Wl,-rpath,$ORIGIN/../lib']);
  const output = join(result.root, distribution);
  assert.deepEqual(readdirSync(output).sort(), [linuxImage, linuxImage + '.sha256', linuxImage + '.sig']);
  const bytes = readFileSync(join(output, linuxImage));
  assert.equal(bytes.toString(), 'final-appimage');
  const digest = createHash('sha256').update(bytes).digest('hex');
  assert.equal(readFileSync(join(output, linuxImage + '.sha256'), 'utf8'), digest + '  ' + linuxImage + '\n');
  verifyArtifact({
    bytes, fileName: linuxImage, signature: readFileSync(join(output, linuxImage + '.sig'), 'utf8'),
    publicKey: signingEnv.RHYTHM_UPDATER_PUBKEY, version,
  });

  const unkeyed = build(t, linux);
  assert.equal(unkeyed.status, 0, unkeyed.stderr);
  assert.deepEqual(readdirSync(join(unkeyed.root, distribution)).sort(), [linuxImage, linuxImage + '.sha256']);
});

test('a library the build system lacks stops the Linux package before distribution', options, (t) => {
  const result = build(t, { ...linux, failAt: 'missing-library' });
  assert.notEqual(result.status, 0);
  assert.match(result.stderr, /libssl\.so\.3, needed by .*rhythm, is not installed on this system/);
  assert.ok(!result.commands.includes('appimagetool'));
  assert.ok(!existsSync(join(result.root, distribution)));
});

test('Linux no-bundle and dev compile without the AppImage tools or run path', options, (t) => {
  const compiled = build(t, { ...linux, args: ['build', '--debug', '--no-bundle'] });
  assert.equal(compiled.status, 0, compiled.stderr);
  assert.deepEqual(compiled.commands, ['rustc', 'cargo', 'stage-llama', 'cargo']);
  assert.deepEqual(compiled.calls[3].args, ['build', '--locked', '-p', 'rhythm']);
  assert.equal(compiled.calls[3].flags, undefined);
  assert.ok(!existsSync(join(compiled.root, 'target/debug/bundle')));
  const dev = build(t, { ...linux, args: ['dev'] });
  assert.equal(dev.status, 0, dev.stderr);
  assert.deepEqual(dev.commands, ['rustc', 'cargo', 'stage-llama', 'cargo']);
  assert.deepEqual(dev.calls.at(-1).args, ['run', '--locked', '-p', 'rhythm', '--']);
  // The staged build (the stub stages a macOS layout) sits where a Cargo-output
  // executable finds its resources.
  assert.ok(existsSync(join(dev.root, 'target', 'debug', 'llama', 'metal', 'llama-server')));
});

test('the shared command runner fails on any nonzero exit and names the command', () => {
  const seen = [];
  const replies = { ok: { status: 0 }, one: { status: 1, stderr: ' broken \n' }, missing: { error: new Error('spawn missing ENOENT') } };
  const run = commandRunner({
    cwd: '/checkout',
    env: { A: '1' },
    spawn(command, args, options) {
      seen.push(options);
      return replies[command];
    },
  });
  run('ok', [], { envOverrides: { B: '2' } });
  assert.deepEqual(seen[0].env, { A: '1', B: '2' });
  assert.equal(seen[0].cwd, '/checkout');
  // Exit status 1 is the usual failure; only captured output is shown.
  assert.throws(() => run('one', ['build', '--release']), { message: 'one build --release failed (1).' });
  assert.throws(() => run('one', ['build'], { capture: true }), { message: 'one build failed (1).\nbroken' });
  assert.throws(() => run('missing', []), { message: 'spawn missing ENOENT' });
});
