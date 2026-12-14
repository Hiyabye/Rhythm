import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { desktop } from '../scripts/desktop-windows.mjs';
import { linuxLicenses, macosLicenses, windowsLicenses } from '../scripts/licenses.mjs';
import { nsisPin, stageNsis } from '../scripts/stage-nsis.mjs';
import { verifyArtifact } from '../scripts/verify-update.mjs';
import { signingEnv } from './fixtures/updater-signing/fixture.mjs';

const production = 'io.github.hiyabye.rhythm';
const validation = 'io.github.hiyabye.rhythm.gpui.validation';
const identities = {
  production: { identifier: production, 'product-name': 'Rhythm' },
  validation: { identifier: validation, 'product-name': 'Rhythm Validation' },
};
const version = '0.0.0';
// A release build without the switch is the production app.
const installer = 'Rhythm_0.0.0_x64-setup.exe';
const validationInstaller = 'Rhythm Validation_0.0.0_x64-setup.exe';
const dlls = ['msvcp140.dll', 'vcruntime140.dll', 'vcruntime140_1.dll'];
const llamaFiles = ['cpu/llama-server.exe', 'cpu/ggml.dll', 'cpu/support/license.txt'];
const stageOrder = ['host', 'metadata', 'vc-runtime', 'llama', 'build', 'nsis', 'makensis'];
const digest = (bytes) => createHash('sha256').update(bytes).digest('hex');

function tempRoot(t) {
  const cwd = mkdtempSync(join(tmpdir(), 'rhythm 테스트 '));
  t.after(() => rmSync(cwd, { recursive: true, force: true }));
  return cwd;
}

function write(path, content) {
  mkdirSync(dirname(path), { recursive: true });
  writeFileSync(path, content);
}

function fixture(t, { fail, host = 'x86_64-pc-windows-msvc', cargoTarget, pkg = {}, binaryIdentifier, ...overrides } = {}) {
  const cwd = tempRoot(t);
  const target = join(cwd, 'target');
  const distribution = join(target, 'release', 'distribution');
  const home = join(cwd, 'home');
  const calls = [];
  const result = { cwd, target, home, distribution, calls, logs: [] };
  const metadata = pkg.metadata ?? {
    production: { ...identities.production, ...pkg.production },
    validation: { ...identities.validation, ...pkg.validation },
  };
  const settings = {
    platform: 'win32', arch: 'x64', env: {}, args: ['build'], cwd, home,
    spawn(command, argv, options) {
      let step;
      if (command === 'rustc') step = 'host';
      else if (command === 'cargo') step = argv[0];
      else if (argv[2]?.endsWith('stage-vc-runtime.ps1')) step = 'vc-runtime';
      else if (command === process.execPath && argv[0]?.endsWith('stage-llama.mjs')) step = 'llama';
      else if (command === result.makensis) step = 'makensis';
      else assert.fail('Unexpected command ' + command);
      calls.push([step, command, argv, options]);
      if (step === fail) return { status: 8, stderr: 'injected failure' };
      switch (step) {
        case 'host':
          return { status: 0, stdout: 'host: ' + host + '\n' };
        case 'metadata':
          return { status: 0, stdout: JSON.stringify({
            target_directory: cargoTarget ?? target,
            packages: [{ name: 'rhythm', version, authors: pkg.authors ?? ['Hiyabye'], metadata: { rhythm: metadata },
              ...(pkg.version ? { version: pkg.version } : {}),
            }],
          }) };
        case 'vc-runtime':
          for (const dll of dlls) write(join(cwd, 'apps', 'desktop', 'binaries', 'vc-runtime', dll), dll);
          break;
        case 'llama':
          for (const file of llamaFiles) write(join(cwd, 'apps', 'desktop', 'binaries', 'llama', file), file);
          break;
        case 'build': {
          // Like build.rs: only a release build without debug assertions or the
          // switch compiles the production identity in.
          const kind = argv.includes('--release') && options.env.RHYTHM_VALIDATION_BUILD !== '1'
            && options.env.CARGO_PROFILE_RELEASE_DEBUG_ASSERTIONS !== 'true' ? 'production' : 'validation';
          const compiled = Buffer.from(binaryIdentifier ?? metadata[kind].identifier);
          write(join(target, argv.includes('--release') ? 'release' : 'debug', 'rhythm.exe'), Buffer.concat([compiled, Buffer.alloc(1536 - compiled.length)]));
          break;
        }
        case 'makensis': {
          result.defines = Object.fromEntries(argv.filter((arg) => arg.startsWith('/D'))
            .map((arg) => arg.slice(2).split(/=(.*)/s, 2)));
          result.include = readFileSync(result.defines.FILES_INCLUDE, 'utf8');
          write(result.defines.OUTFILE, 'fake NSIS installer bytes');
          break;
        }
      }
      return { status: 0 };
    },
    async stage({ extractDir, env }) {
      calls.push(['nsis']);
      result.stageEnv = env;
      if (fail === 'nsis') throw new Error('NSIS stage failed (8).');
      result.makensis = join(extractDir, 'nsis-' + nsisPin.version, 'Bin', 'makensis.exe');
      return result.makensis;
    },
    log(line) {
      result.logs.push(line);
    },
    ...overrides,
  };
  for (const source of windowsLicenses.values()) write(join(cwd, source), source);
  result.run = () => desktop(settings);
  return result;
}

test('Windows preflight requires an x64 Windows MSVC host and portable CPU flags', async (t) => {
  for (const overrides of [{ platform: 'darwin' }, { arch: 'arm64' }]) {
    const build = fixture(t, overrides);
    await assert.rejects(build.run, /require Windows 11 x64/);
    assert.deepEqual(build.calls, []);
  }
  const gnu = fixture(t, { host: 'x86_64-pc-windows-gnu' });
  await assert.rejects(gnu.run, /Install the x86_64-pc-windows-msvc/);
  assert.deepEqual(gnu.calls.map(([step]) => step), ['host']);
  for (const key of ['RUSTFLAGS', 'CARGO_ENCODED_RUSTFLAGS', 'CARGO_BUILD_RUSTFLAGS', 'CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS']) {
    // Every Windows mode refuses it, not only release builds.
    for (const args of [['build'], ['build', '--debug'], ['dev']]) {
      const build = fixture(t, { args, env: { [key]: '-C target-cpu=native' } });
      await assert.rejects(build.run, /Portable Windows releases cannot use target-cpu=native/);
      assert.deepEqual(build.calls, []);
    }
  }
});

test('Windows rejects unsupported modes and flags before starting tools', async (t) => {
  const mode = fixture(t, { args: ['release'] });
  await assert.rejects(mode.run, /Unknown Windows desktop mode: release/);
  for (const flag of ['--config', '--bundles=nsis', '--target', '--release', '-c']) {
    const build = fixture(t, { args: ['build', flag] });
    await assert.rejects(build.run, { message: 'Unknown Windows build flag: ' + flag });
    assert.deepEqual(build.calls, []);
  }
});

test('distribution requires both updater keys or neither and drops obsolete files before preflight', async (t) => {
  for (const key of ['RHYTHM_UPDATER_PRIVATE_KEY', 'RHYTHM_UPDATER_PUBKEY']) {
    const build = fixture(t, { env: { [key]: 'available' } });
    write(join(build.distribution, 'old.exe'), 'obsolete');
    await assert.rejects(build.run, /Set both RHYTHM_UPDATER_PRIVATE_KEY and RHYTHM_UPDATER_PUBKEY/);
    assert.deepEqual(build.calls, []);
    assert.equal(existsSync(build.distribution), false);
  }
});

test('a keyed distribution publishes the installer, checksum and updater signature', async (t) => {
  const build = fixture(t, {
    env: { ...signingEnv, rhythm_updater_private_key: 'disposable alias', tauri_signing_private_key_password: 'old name' },
  });
  await build.run();
  const childEnvs = build.calls.filter(([, , , options]) => options)
    .map(([step, , , options]) => [step, options.env]);
  for (const [step, env] of [...childEnvs, ['nsis', build.stageEnv]]) {
    assert.ok(!Object.keys(env).some((name) => /^(RHYTHM_UPDATER|TAURI_SIGNING)_PRIVATE_KEY(_PASSWORD)?$/i.test(name)), step);
    assert.equal(env.RHYTHM_UPDATER_PUBKEY, signingEnv.RHYTHM_UPDATER_PUBKEY);
  }
  const { distribution } = build;
  assert.deepEqual(readdirSync(distribution).sort(), [installer, installer + '.sha256', installer + '.sig']);
  verifyArtifact({
    bytes: readFileSync(join(distribution, installer)), fileName: installer,
    signature: readFileSync(join(distribution, installer + '.sig'), 'utf8'),
    publicKey: signingEnv.RHYTHM_UPDATER_PUBKEY, version,
  });

  const invalid = fixture(t, { env: { ...signingEnv, RHYTHM_UPDATER_PRIVATE_KEY_PASSWORD: 'wrong' } });
  await assert.rejects(invalid.run, /Check the password and key/);
  assert.deepEqual(invalid.calls.map(([step]) => step), stageOrder);
  assert.ok(!readdirSync(join(invalid.target, 'release')).some((name) => name.startsWith('distribution')));
});

test('Windows refuses mismatched identity and external Cargo target directories', async (t) => {
  for (const [pkg, expected] of [
    [{ validation: { 'product-name': 'Rhythm' } }, /Only the production identifier/],
    [{ validation: { 'product-name': 'Rhythm_override' } }, /Only the production identifier/],
    [{ validation: { identifier: production } }, /Only the production identifier/],
    [{ production: { 'product-name': 'Rhythm Validation' } }, /Only the production identifier/],
    [{ validation: { identifier: 'IO.github.hiyabye.rhythm' } }, /ending with \.validation/],
    [{ production: { identifier: validation, 'product-name': 'Rhythm Test' } }, /must use io\.github\.hiyabye\.rhythm/],
    [{ metadata: { production: identities.production } }, /Invalid rhythm package\.metadata\.rhythm\.validation/],
    [{ validation: { 'product-name': validation } }, /distinct from its profile/],
    ...[[], ['Hiyabye', 'Other'], ['Hiya"bye'], ['$PLUGINSDIR'], ['Hiya:bye'], [' ']]
      .map((authors) => [{ authors }, /exactly one plain publisher in authors/]),
  ]) {
    const build = fixture(t, { pkg, env: { RHYTHM_VALIDATION_BUILD: '1' } });
    await assert.rejects(build.run, expected);
    assert.deepEqual(build.calls.map(([step]) => step), ['host', 'metadata']);
  }
  const build = fixture(t, { cargoTarget: join(tmpdir(), 'elsewhere') });
  await assert.rejects(build.run, /Windows desktop builds require Cargo's target directory/);
  assert.deepEqual(build.calls.map(([step]) => step), ['host', 'metadata']);
});

test('Windows release builds the production app; debug, dev and the switch build the validation app', async (t) => {
  const release = fixture(t);
  await release.run();
  assert.deepEqual(release.logs, ['Rhythm desktop identity: production, Rhythm (io.github.hiyabye.rhythm)']);
  assert.deepEqual([release.defines.BUNDLEID, release.defines.PRODUCTNAME], [production, 'Rhythm']);
  assert.deepEqual(readdirSync(release.distribution).sort(), [installer, installer + '.sha256']);
  assert.equal(release.calls[4][3].env.RHYTHM_VALIDATION_BUILD, undefined);

  const switched = fixture(t, { env: { RHYTHM_VALIDATION_BUILD: '1' } });
  await switched.run();
  assert.deepEqual(switched.logs, ['Rhythm desktop identity: validation, Rhythm Validation (' + validation + ')']);
  assert.deepEqual([switched.defines.BUNDLEID, switched.defines.PRODUCTNAME], [validation, 'Rhythm Validation']);
  assert.deepEqual(readdirSync(switched.distribution).sort(), [validationInstaller, validationInstaller + '.sha256']);
  // Cargo compiles the same identity in, so it must see the switch too.
  assert.equal(switched.calls[4][3].env.RHYTHM_VALIDATION_BUILD, '1');

  for (const args of [['build', '--debug'], ['dev']]) {
    const build = fixture(t, { args });
    await build.run();
    assert.deepEqual(build.logs, ['Rhythm desktop identity: validation, Rhythm Validation (' + validation + ')'], args.join(' '));
  }
});

test('Windows refuses an invalid validation switch before starting tools', async (t) => {
  for (const value of ['0', '', 'true', ' 1']) {
    for (const args of [['dev'], ['build'], ['build', '--debug'], ['build', '--no-bundle']]) {
      const build = fixture(t, { args, env: { RHYTHM_VALIDATION_BUILD: value } });
      write(join(build.distribution, 'stale-setup.exe'), 'obsolete');
      await assert.rejects(build.run, /RHYTHM_VALIDATION_BUILD must be 1 or unset/);
      assert.deepEqual(build.calls, []);
    }
  }
});

test('Windows never ships a release build with debug assertions forced on as production', async (t) => {
  const build = fixture(t, { env: { CARGO_PROFILE_RELEASE_DEBUG_ASSERTIONS: 'true' } });
  await assert.rejects(build.run, /was not compiled with the production identity io\.github\.hiyabye\.rhythm\./);
  assert.deepEqual(build.calls.map(([step]) => step), stageOrder.slice(0, 5));
  assert.equal(existsSync(build.distribution), false);
});

test('Windows never packages a binary compiled with the other identity', async (t) => {
  for (const [env, binaryIdentifier, kind] of [
    [{}, validation, 'production'],
    [{ RHYTHM_VALIDATION_BUILD: '1' }, production, 'validation'],
  ]) {
    const build = fixture(t, { env, binaryIdentifier });
    await assert.rejects(build.run, new RegExp('was not compiled with the ' + kind + ' identity'));
    assert.deepEqual(build.calls.map(([step]) => step), stageOrder.slice(0, 5));
    assert.equal(existsSync(build.distribution), false);
  }
});

test('Windows stages VC runtime, llama, Cargo, pinned NSIS and makensis in order', async (t) => {
  const env = { RHYTHM_POWERSHELL: 'C:\\Tools Folder\\pwsh.exe', RUSTFLAGS: '-C debuginfo=1', CARGO_HOME: 'C:\\Cargo Cache' };
  const build = fixture(t, { env });
  await build.run();
  assert.deepEqual(build.calls.map(([step]) => step), stageOrder);
  assert.deepEqual(build.calls[1][2], ['metadata', '--no-deps', '--format-version', '1', '--locked']);
  assert.deepEqual(build.calls[2].slice(1, 3), [env.RHYTHM_POWERSHELL,
    ['-NoProfile', '-File', join(build.cwd, 'scripts', 'stage-vc-runtime.ps1')]]);
  const [, , argv, options] = build.calls[4];
  assert.deepEqual(argv, ['build', '--locked', '--release', '-p', 'rhythm']);
  assert.deepEqual(options.env.CARGO_ENCODED_RUSTFLAGS.split('\x1f'), [
    '-C', 'debuginfo=1', '--remap-path-prefix=' + build.home + '=C:\\home',
    '--remap-path-prefix=C:\\Cargo Cache=C:\\cargo', '--remap-path-prefix=' + build.cwd + '=C:\\rhythm',
  ]);
  assert.deepEqual(build.calls[6][2].slice(0, 4), ['-INPUTCHARSET', 'UTF8', '-OUTPUTCHARSET', 'UTF8']);
  assert.equal(build.calls[6][2].at(-1), join(build.cwd, 'scripts', 'installer-template.nsi'));
});

test('a failed Windows stage stops later commands and removes the previous distribution', async (t) => {
  for (const fail of stageOrder.slice(2)) {
    const build = fixture(t, { fail });
    write(join(build.distribution, 'stale-setup.exe'), 'obsolete');
    await assert.rejects(build.run, fail === 'vc-runtime' ? /VC runtime staging failed using powershell\.exe/ : /failed \(8\)/);
    assert.deepEqual(build.calls.map(([step]) => step), stageOrder.slice(0, stageOrder.indexOf(fail) + 1));
    assert.equal(existsSync(build.distribution), false);
    const releaseDir = join(build.target, 'release');
    if (existsSync(releaseDir)) assert.deepEqual(readdirSync(releaseDir).filter((name) => name.startsWith('nsis-')), []);
  }
});

test('makensis receives the metadata and exact payload, and release publishes both files', async (t) => {
  const build = fixture(t);
  write(join(build.distribution, 'stale-setup.exe'), 'obsolete');
  await build.run();
  const { defines, include, cwd, target, distribution } = build;
  const scratch = dirname(defines.OUTFILE);
  const src = join(cwd, 'apps', 'desktop', 'binaries');
  const expected = [
    ['rhythm.exe', join(target, 'release', 'rhythm.exe')],
    ...dlls.map((dll) => [dll, join(src, 'vc-runtime', dll)]),
    ...[...windowsLicenses].map(([name, path]) => ['licenses\\' + name, join(cwd, path)]),
    ...llamaFiles.map((file) => ['llama\\' + file.replaceAll('/', '\\'), join(src, 'llama', file)]),
  ];
  assert.deepEqual(defines, {
    BUNDLEID: production, PRODUCTNAME: 'Rhythm', MANUFACTURER: 'github', PUBLISHER: 'Hiyabye', VERSION: version,
    INSTALLMODE: 'currentUser', ESTIMATEDSIZE: '2',
    OUTFILE: join(scratch, installer), FILES_INCLUDE: join(scratch, 'files.nsh'),
  });
  assert.equal(dirname(scratch), join(target, 'release'));
  assert.deepEqual([...include.matchAll(/^\s+File \/a "\/oname=([^"]+)" "([^"]+)"$/gm)]
    .map(([, file, path]) => [file, path]).sort(), expected.sort());
  assert.deepEqual([...include.matchAll(/^\s+Delete "\$INSTDIR\\([^"]+)"$/gm)]
    .map(([, file]) => file).sort(), expected.map(([file]) => file).sort());
  assert.deepEqual([...include.matchAll(/^\s+RMDir \/REBOOTOK "\$INSTDIR\\([^"]+)"$/gm)]
    .map(([, dir]) => dir), ['llama\\cpu\\support', 'llama\\cpu', 'llama', 'licenses']);
  assert.deepEqual([...include.matchAll(/^\s+CreateDirectory "\$INSTDIR\\([^"]+)"$/gm)]
    .map(([, dir]) => dir), ['licenses', 'llama', 'llama\\cpu', 'llama\\cpu\\support']);
  assert.deepEqual([...include.matchAll(/!insertmacro MUI_LANGUAGE "([^"]+)"/g)].map(([, language]) => language), ['Korean', 'English']);
  assert.deepEqual([...include.matchAll(/!include "([^"]+)"/g)].map(([, path]) => path),
    ['Korean', 'English'].map((language) => join(cwd, 'scripts', 'nsis', language + '.nsh')));
  assert.deepEqual(readdirSync(distribution).sort(), [installer, installer + '.sha256']);
  const bytes = readFileSync(join(distribution, installer));
  assert.equal(bytes.toString(), 'fake NSIS installer bytes');
  assert.equal(readFileSync(join(distribution, installer + '.sha256'), 'utf8'), digest(bytes) + '  ' + installer + '\n');

  const other = fixture(t, { pkg: { validation: { 'product-name': 'Rhythm Test' }, version: '9.8.7' }, env: { RHYTHM_VALIDATION_BUILD: '1' } });
  await other.run();
  assert.deepEqual(readdirSync(other.distribution).sort(), ['Rhythm Test_9.8.7_x64-setup.exe', 'Rhythm Test_9.8.7_x64-setup.exe.sha256']);
});

test('debug and no-bundle builds leave release distribution alone', async (t) => {
  for (const [flags, cargoFlags, hasInstaller] of [
    [['--debug'], [], true],
    [['--no-bundle'], ['--release'], false],
    [['--debug', '--no-bundle'], [], false],
  ]) {
    const build = fixture(t, { args: ['build', ...flags], env: { RHYTHM_UPDATER_PRIVATE_KEY: 'ignored' } });
    await build.run();
    assert.deepEqual(build.calls.map(([step]) => step), hasInstaller ? stageOrder : stageOrder.slice(0, 5));
    assert.deepEqual(build.calls[4][2], ['build', '--locked', ...cargoFlags, '-p', 'rhythm']);
    assert.equal(existsSync(build.distribution), false);
    const debugInstaller = join(build.target, 'debug', 'bundle', 'nsis', validationInstaller);
    assert.equal(existsSync(debugInstaller), hasInstaller);
    if (flags.includes('--debug')) assert.equal(build.calls[4][3].env.CARGO_ENCODED_RUSTFLAGS, undefined);
  }
});

test('Windows dev replaces the llama tree, stages VC DLLs beside the binary and forwards arguments', async (t) => {
  const build = fixture(t, { args: ['dev', '--autostart'] });
  const debug = join(build.target, 'debug');
  write(join(debug, 'llama', 'old.dll'), 'old');
  await build.run();
  assert.deepEqual(build.calls.map(([step]) => step), ['host', 'metadata', 'vc-runtime', 'llama', 'run']);
  assert.deepEqual(build.calls[4][2], ['run', '--locked', '-p', 'rhythm', '--', '--autostart']);
  assert.equal(existsSync(join(debug, 'llama', 'old.dll')), false);
  for (const file of llamaFiles) assert.equal(readFileSync(join(debug, 'llama', file), 'utf8'), file);
  for (const dll of dlls) assert.equal(readFileSync(join(debug, dll), 'utf8'), dll);
});

function nsisFixture(t, content, { missing = false, replies } = {}) {
  const cwd = tempRoot(t);
  const extractDir = join(cwd, 'target', 'release', 'unpack');
  const bytes = Buffer.from('fake pinned zip');
  const pin = { ...nsisPin, bytes: bytes.length, sha256: digest(bytes) };
  const archive = join(cwd, 'target', 'nsis-cache', 'nsis-' + pin.version + '.zip');
  const makensis = join(extractDir, 'nsis-' + pin.version, 'Bin', 'makensis.exe');
  const downloads = [];
  const commands = [];
  const waits = [];
  mkdirSync(extractDir, { recursive: true });
  return {
    archive, bytes, makensis, downloads, commands, waits,
    run: () => stageNsis({
      cwd, extractDir, pin, env: { SystemRoot: 'D:\\Windows' },
      wait: async (ms) => { waits.push(ms); },
      log: () => {},
      fetchImpl: async (url) => {
        downloads.push(url);
        const reply = replies ? replies.shift() : undefined;
        if (reply instanceof Error) throw reply;
        if (typeof reply === 'number') return new Response('', { status: reply });
        return new Response(content ?? bytes);
      },
      run(command, argv) {
        commands.push(command);
        assert.equal(command, join('D:\\Windows', 'System32', 'tar.exe'));
        assert.deepEqual(argv, ['-xf', archive, '-C', extractDir]);
        if (!missing) write(makensis, 'official pinned tool');
      },
    }),
  };
}

test('NSIS stage validates the downloaded bytes and reuses a verified cache', async (t) => {
  const stage = nsisFixture(t);
  write(stage.archive, 'corrupt cached zip');
  assert.equal(await stage.run(), stage.makensis);
  assert.deepEqual(readFileSync(stage.archive), stage.bytes);
  assert.equal(await stage.run(), stage.makensis);
  assert.deepEqual(stage.downloads, [nsisPin.url]);
  assert.equal(stage.commands.length, 2);
});

test('NSIS stage retries server errors and network failures, but not client errors', async (t) => {
  const stage = nsisFixture(t, undefined, { replies: [504, new TypeError('fetch failed'), 429] });
  assert.equal(await stage.run(), stage.makensis);
  assert.equal(stage.downloads.length, 4);
  assert.deepEqual(stage.waits, [5000, 10000, 20000]);
  assert.deepEqual(readFileSync(stage.archive), stage.bytes);

  const missing = nsisFixture(t, undefined, { replies: [404] });
  await assert.rejects(missing.run, /Download failed \(404\)/);
  assert.equal(missing.downloads.length, 1);
  assert.deepEqual(missing.waits, []);
  assert.equal(existsSync(missing.archive), false);
  assert.deepEqual(missing.commands, []);
});

test('NSIS stage rejects invalid size, same-size wrong hash and a missing pinned tool', async (t) => {
  for (const [content, message] of [
    ['too short', /pinned size and SHA-256/],
    ['fake pinned ziq', /pinned size and SHA-256/],
    ['too much content for the pinned zip', /larger than the pinned/],
  ]) {
    const stage = nsisFixture(t, content);
    await assert.rejects(stage.run, message);
    assert.equal(existsSync(stage.archive), false);
    assert.equal(existsSync(stage.archive + '.part'), false);
    assert.deepEqual(stage.commands, []);
  }
  const stage = nsisFixture(t, undefined, { missing: true });
  await assert.rejects(stage.run, /Pinned NSIS archive did not contain/);
  assert.equal(stage.commands.length, 1);
});

test('the static installer and vendored includes use only stock NSIS', () => {
  const files = ['installer-template.nsi', 'installer-hooks.nsh',
    ...readdirSync(new URL('../scripts/nsis/', import.meta.url)).map((file) => 'nsis/' + file)];
  for (const file of files) {
    const source = readFileSync(new URL('../scripts/' + file, import.meta.url), 'utf8');
    assert.doesNotMatch(source, /\{\{|nsis_tauri_utils|NSISdl|WEBVIEW/i, file);
  }
  const script = readFileSync(new URL('../scripts/installer-template.nsi', import.meta.url), 'utf8');
  assert.match(script, /\$\{VersionCompare\}/);
  assert.match(script, /Exec .+\$INSTDIR/);
  assert.match(script, /GetOptions\} \$CMDLINE "\/R"/);
  assert.match(script, /GetOptions\} \$CMDLINE "\/UPDATE"/);
  assert.match(script, /RMDir \/r "\$INSTDIR\\llama\\cpu"/);
  // VersionCompare returns 0/1/2; Tauri's SemverCompare mapping must not return.
  assert.doesNotMatch(script, /\$R0 = -1/);
  // The language files use it in their reinstall strings.
  assert.match(script, /^Var ExistingVersionKind$/m);
});

test('installer messages come from both language files, and the shown publisher is not the registry name', () => {
  const read = (file) => readFileSync(new URL('../scripts/' + file, import.meta.url), 'utf8');
  const strings = (language) => [...read('nsis/' + language + '.nsh')
    .matchAll(new RegExp('^LangString (\\w+) \\$\\{LANG_' + language.toUpperCase() + '\\} "(.*)"$', 'gm'))]
    .map(([, name, text]) => [name, text]);
  const korean = new Map(strings('Korean'));
  const english = new Map(strings('English'));
  assert.deepEqual([...korean.keys()].sort(), [...english.keys()].sort());
  // Korean Windows labels the button 확인.
  assert.doesNotMatch([...korean.values()].join('\n'), /'OK'|\.\.$/m);
  const sources = ['installer-template.nsi', 'installer-hooks.nsh', 'nsis/process.nsh'].map(read).join('\n');
  const boxes = [...sources.matchAll(/^\s*[^;\n]*MessageBox \w+ ("[^"]*"|\$\w+)/gm)].map(([, text]) => text);
  assert.ok(boxes.length > 20);
  for (const text of boxes) {
    if (text.startsWith('$')) continue;
    const name = text.match(/^"\$\((\w+)\)"$/)?.[1];
    assert.ok(name && korean.has(name), 'MessageBox text must be one LangString: ' + text);
  }
  for (const [, name] of sources.matchAll(/\$\((\w+)\)/g)) assert.ok(korean.has(name), name);
  const script = read('installer-template.nsi');
  assert.match(script, /"Publisher" "\$\{PUBLISHER\}"/);
  assert.match(script, /VIAddVersionKey "CompanyName" "\$\{PUBLISHER\}"/);
  assert.match(script, /^BrandingText "\$\{PRODUCTNAME\} \$\{VERSION\}"$/m);
  // Upgrades find the install folder under the MANUFACTURER key.
  assert.match(script, /!define MANUKEY "Software\\\$\{MANUFACTURER\}"/);
  for (const [, file] of script.matchAll(/!define MUI_(?:UN)?(?:ICON|WELCOMEFINISHPAGE_BITMAP) "([^"]+)"/g)) {
    assert.ok(existsSync(new URL('../scripts/' + file.replaceAll('\\', '/'), import.meta.url)), file);
  }
});

test('the uninstaller has the app remove its agent CLI command, except for an update', () => {
  const script = readFileSync(new URL('../scripts/installer-template.nsi', import.meta.url), 'utf8')
    .replace(/^\s*;.*$/gm, '');
  const section = script.match(/^Section Uninstall\n([\s\S]+?)^SectionEnd/m)[1];
  const call = section.match(/\$\{If\} \$UpdateMode <> 1\s+ExecWait '"\$INSTDIR\\\$\{MAINBINARYNAME\}\.exe" (--[\w-]+)'\s+\$\{EndIf\}/);
  assert.ok(call, 'the uninstaller runs the app with its removal flag outside update mode');
  // Before the files go. A Rust test checks that the app handles the flag.
  assert.ok(section.indexOf(call[0]) < section.indexOf('!insertmacro RhythmUninstallFiles'));
  // Only the empty folder; another file of the launcher's name stays.
  assert.match(section, /^\s*RMDir "\$INSTDIR\\bin"$/m);
  assert.doesNotMatch(section, /RMDir \/r "\$INSTDIR\\bin"/);
});

test('the uninstaller never asks for a language', () => {
  const script = readFileSync(new URL('../scripts/installer-template.nsi', import.meta.url), 'utf8')
    .replace(/^\s*;.*$/gm, '');
  // MUI_UNGETLANGUAGE shows the English LangDLL dialog when no language was
  // saved, as after a silent install (#615).
  assert.doesNotMatch(script, /MUI_UNGETLANGUAGE|MUI_LANGDLL_DISPLAY|LangDLL::|MUI_RESERVEFILE_LANGDLL/);
  const init = script.match(/^Function un\.onInit\n([\s\S]+?)^FunctionEnd/m)[1];
  assert.match(init, /ReadRegStr \$R0 \$\{MUI_LANGDLL_REGISTRY_ROOT\} "\$\{MUI_LANGDLL_REGISTRY_KEY\}" "\$\{MUI_LANGDLL_REGISTRY_VALUENAME\}"\s+\$\{If\} \$R0 != ""\s+StrCpy \$LANGUAGE \$R0\s+\$\{EndIf\}/);
});

test('update installs give the app a bounded grace period before the existing process check', () => {
  const script = readFileSync(new URL('../scripts/installer-template.nsi', import.meta.url), 'utf8');
  const process = readFileSync(new URL('../scripts/nsis/process.nsh', import.meta.url), 'utf8');
  assert.match(script, /\$\{If\} \$UpdateMode = 1\s+!insertmacro WaitForUpdateAppExit [^\n]+\s+\$\{EndIf\}\s+!insertmacro CheckIfAppIsRunning/);
  assert.equal([...script.matchAll(/!insertmacro WaitForUpdateAppExit/g)].length, 1);
  const wait = process.match(/!macro WaitForUpdateAppExit [^\n]+\n([\s\S]+?)\n!macroend/)[1];
  assert.match(wait, /RestartManager_RegisterFile[\s\S]+StrCpy \$R9 60[\s\S]+RmGetList/);
  assert.match(wait, /\$0 != \$\{ERROR_MORE_DATA\}\s+\$\{ExitDo\}/);
  assert.match(wait, /Sleep 250\s+IntOp \$R9 \$R9 - 1\s+\$\{LoopUntil\} \$R9 = 0/);
  assert.match(wait, /RestartManager_EndSession/);
  assert.doesNotMatch(wait, /RmShutdown/);
});

test('the CI install check covers the passive update and the real uninstaller exit code', () => {
  const check = readFileSync(new URL('../scripts/ci-install-check.ps1', import.meta.url), 'utf8');
  assert.match(check, /-ArgumentList '\/P \/UPDATE'/);
  // In place, so the exit code is the uninstaller's and not its %TEMP% stub's.
  assert.match(check, /-ArgumentList "\/S _\?=\$installDir"/);
  assert.match(check, /\} finally \{/);
  assert.doesNotMatch(check, /\$profile\b/i);
  // Get-ItemPropertyValue throws for a value the uninstaller removed from a kept key.
  assert.doesNotMatch(check, /Get-ItemPropertyValue -LiteralPath \$manufacturerKey/);
});

test('the CI install check expects the Windows license notices, not every assets/licenses file', () => {
  const check = readFileSync(new URL('../scripts/ci-install-check.ps1', import.meta.url), 'utf8');
  // Linux-only notices are in assets/licenses/ but not in the installer (#698).
  assert.match(check, /Join-Path \$PSScriptRoot 'licenses\.mjs'/);
  assert.match(check, /const \{ windowsLicenses \} = await import\(process\.argv\[1\]\)/);
  assert.match(check, /\$licenseNames -cnotcontains 'Rhythm-GPL-3\.0\.txt'/);
  assert.doesNotMatch(check, /assets\\licenses/);
});

test('the project-local Windows environment keeps Cargo output in the checkout', () => {
  // Desktop builds refuse any target directory but the checkout's target/.
  const env = readFileSync(new URL('../scripts/windows-env.ps1', import.meta.url), 'utf8');
  assert.doesNotMatch(env, /CARGO_TARGET_DIR/);
});

test('a fresh per-user install keeps the default folder under Programs', () => {
  const script = readFileSync(new URL('../scripts/installer-template.nsi', import.meta.url), 'utf8');
  assert.match(script, /StrCpy \$INSTDIR "\$LOCALAPPDATA\\Programs\\\$\{PRODUCTNAME\}"\s+Call RestorePreviousInstallLocation/);
  assert.doesNotMatch(script, /\$LOCALAPPDATA\\\$\{PRODUCTNAME\}/);
  const check = readFileSync(new URL('../scripts/ci-install-check.ps1', import.meta.url), 'utf8');
  assert.match(check, /\$installDir = Join-Path \$env:LOCALAPPDATA "Programs\\\$product"/);
});

test('every platform includes the shared notices plus only its own', () => {
  const licenses = readdirSync(new URL('../assets/licenses/', import.meta.url)).map((name) => 'assets/licenses/' + name);
  const windowsOnly = ['assets/licenses/Microsoft-VC-Runtime-NOTICE.txt'];
  const linuxOnly = ['AppImage-runtime-NOTICE.txt', 'OpenSSL-Apache-2.0.txt', 'GCC-Runtime-Library-Exception-3.1.txt',
    'tokio-openssl-MIT.txt']
    .map((name) => 'assets/licenses/' + name);
  const shared = licenses.filter((path) => !windowsOnly.includes(path) && !linuxOnly.includes(path));
  assert.deepEqual([...macosLicenses.values()].sort(), ['LICENSE', ...shared].sort());
  assert.deepEqual([...windowsLicenses.values()].sort(), ['LICENSE', ...shared, ...windowsOnly].sort());
  assert.deepEqual([...linuxLicenses.values()].sort(), ['LICENSE', ...shared, ...linuxOnly].sort());
});

// Minimal NSIS preprocessor for scripts/installer-hooks.nsh: expands macros,
// !if / !ifndef / !else / !endif, !define, !error and ${VAR} substitutions.
function expandNsisHooks(source, initialDefines) {
  const macros = new Map();
  let current = null;
  for (const rawLine of source.split(/\r?\n/)) {
    const line = rawLine.trim();
    const start = line.match(/^!macro\s+(\w+)$/);
    if (start) {
      current = [];
      macros.set(start[1], current);
      continue;
    }
    if (line === '!macroend') {
      current = null;
      continue;
    }
    if (current) current.push(line);
  }
  const defines = new Map(Object.entries(initialDefines));
  const substitute = (text) => text.replace(/\$\{(\w+)\}/g, (match, name) => (defines.has(name) ? defines.get(name) : match));
  const output = [];
  function runLines(lines) {
    const stack = [];
    const active = () => stack.every((frame) => frame.active);
    for (const raw of lines) {
      if (!raw || raw.startsWith(';')) continue;
      if (raw === '!else') {
        const top = stack.at(-1);
        top.active = top.parentActive && !top.matched;
        top.matched = true;
        continue;
      }
      if (raw === '!endif') {
        stack.pop();
        continue;
      }
      const ifndef = raw.match(/^!ifndef\s+(\w+)$/);
      if (ifndef) {
        const parentActive = active();
        const cond = parentActive && !defines.has(ifndef[1]);
        stack.push({ parentActive, active: cond, matched: cond });
        continue;
      }
      const ifMatch = raw.match(/^!if\s+"([^"]*)"\s*(==|!=)\s*"([^"]*)"$/);
      if (ifMatch) {
        const parentActive = active();
        const left = substitute(ifMatch[1]);
        const right = substitute(ifMatch[3]);
        const cond = parentActive && (ifMatch[2] === '==' ? left === right : left !== right);
        stack.push({ parentActive, active: cond, matched: cond });
        continue;
      }
      if (!active()) continue;
      const errMatch = raw.match(/^!error\s+"([^"]*)"$/);
      if (errMatch) throw new Error(substitute(errMatch[1]));
      const defMatch = raw.match(/^!define\s+(\w+)\s+"([^"]*)"$/);
      if (defMatch) {
        defines.set(defMatch[1], substitute(defMatch[2]));
        continue;
      }
      const callMatch = raw.match(/^!insertmacro\s+(\w+)$/);
      if (callMatch && macros.has(callMatch[1])) {
        runLines(macros.get(callMatch[1]));
        continue;
      }
      output.push(substitute(raw));
    }
  }
  for (const name of ['RHYTHM_CHECK_PROTOCOL_OWNER', 'RHYTHM_CHECK_AUMID_OWNER', 'NSIS_HOOK_POSTINSTALL', 'NSIS_HOOK_POSTUNINSTALL']) {
    runLines(macros.get(name));
  }
  return output.join('\n');
}

test('non-production Windows installer hooks write no production registry keys', () => {
  const source = readFileSync(new URL('../scripts/installer-hooks.nsh', import.meta.url), 'utf8');

  const prod = expandNsisHooks(source, {
    BUNDLEID: 'io.github.hiyabye.rhythm',
    PRODUCTNAME: 'Rhythm',
    MAINBINARYNAME: 'rhythm',
  });
  assert.match(prod, /WriteRegStr HKCU "Software\\Classes\\AppUserModelId\\io\.github\.hiyabye\.rhythm" "DisplayName" "Rhythm"/);
  assert.match(prod, /WriteRegStr HKCU "Software\\Classes\\rhythm-win" "URL Protocol" ""/);
  assert.match(prod, /WriteRegStr HKCU "Software\\Microsoft\\Windows\\CurrentVersion\\Run" "Rhythm\.io\.github\.hiyabye\.rhythm"/);

  const val = expandNsisHooks(source, {
    BUNDLEID: 'io.github.hiyabye.rhythm.validation',
    PRODUCTNAME: 'Rhythm Validation',
    MAINBINARYNAME: 'rhythm',
  });
  assert.match(val, /WriteRegStr HKCU "Software\\Classes\\AppUserModelId\\io\.github\.hiyabye\.rhythm\.validation" "DisplayName" "Rhythm Validation"/);
  assert.match(val, /WriteRegStr HKCU "Software\\Classes\\rhythm-win\.io\.github\.hiyabye\.rhythm\.validation" "URL Protocol" ""/);
  assert.match(val, /WriteRegStr HKCU "Software\\Microsoft\\Windows\\CurrentVersion\\Run" "io\.github\.hiyabye\.rhythm\.validation"/);

  // Assert zero references to production keys/values.
  assert.doesNotMatch(val, /AppUserModelId\\io\.github\.hiyabye\.rhythm"/);
  assert.doesNotMatch(val, /Software\\Classes\\rhythm-win["\\]/);
  assert.doesNotMatch(val, /"Rhythm\.io\.github\.hiyabye\.rhythm"/);
  assert.doesNotMatch(val, /"DisplayName" "Rhythm"/);

  // Non-production identifier with production productName must fail at NSIS compile time.
  assert.throws(() => expandNsisHooks(source, {
    BUNDLEID: 'io.github.hiyabye.rhythm.validation',
    PRODUCTNAME: 'Rhythm',
    MAINBINARYNAME: 'rhythm',
  }), /distinct productName/);
});
