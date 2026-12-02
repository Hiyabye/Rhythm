import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync, readdirSync } from 'node:fs';
import { win32 } from 'node:path';
import { desktop } from '../scripts/desktop-windows.mjs';

const { join, resolve } = win32;

// In-memory stand-in for the release bundle and distribution folder.
function memoryFiles(installers = ['Rhythm_9.8.7_x64-setup.exe']) {
  const written = new Map(), removed = [];
  return {
    written, removed,
    readdir: () => installers,
    read: (path) => path.endsWith('tauri.conf.json') ? JSON.stringify({ version: '9.8.7' }) : Buffer.from('final-installer'),
    write: (path, data) => written.set(path, data),
    remove: (path) => removed.push(path),
  };
}
function build(options = {}) {
  const calls = [], copies = [], environments = [];
  const files = options.files ?? memoryFiles();
  desktop({ platform: 'win32', arch: 'x64', env: {}, cwd: 'D:\\test folder 한글', args: ['build'], home: 'C:\\Users\\builder',
    spawn: (command, args, options) => { calls.push([command, ...args]); environments.push(options.env); return { status: 0, stdout: 'host: x86_64-pc-windows-msvc\n' }; },
    copy: (...args) => copies.push(args), mkdir: () => {}, ...options, files });
  return { calls, copies, environments, files };
}
test('release stages runtime and llama.cpp, then packages without a shell', () => {
  const { calls } = build({ args: ['build', '--config', 'settings with spaces.json'] });
  assert.deepEqual(calls.map(([command]) => command), ['rustc', 'powershell.exe', process.execPath, process.execPath]);
  assert.deepEqual(calls[1], ['powershell.exe', '-NoProfile', '-File', join('D:\\test folder 한글', 'scripts', 'stage-vc-runtime.ps1')]);
  assert.deepEqual(calls[2], [process.execPath, join('D:\\test folder 한글', 'scripts', 'stage-llama.mjs')]);
  assert.deepEqual(calls[3].slice(-3), ['build', '--config', 'settings with spaces.json']);
  assert.ok(!calls.some(([command]) => command === 'cargo'), 'no AI worker is compiled');
});
test('unsupported host and cross compilation fail before build', () => {
  for (const platform of ['darwin', 'linux']) assert.throws(() => build({ platform }), /Windows/);
  assert.throws(() => build({ arch: 'arm64' }), /Windows/);
  assert.throws(() => build({ env: { RUSTFLAGS: '-C target-cpu=native' } }), /Portable/);
  assert.throws(() => build({ env: { CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS: '-Ctarget-cpu=native' } }), /Portable/);
  assert.throws(() => build({ args: ['build', '--target=x86_64-pc-windows-gnu'] }), /Cross/);
});
test('failed llama.cpp staging never invokes Tauri', () => {
  const commands = [];
  assert.throws(() => build({ spawn: (command, args) => {
    commands.push(args.at(-1));
    return { status: String(args.at(-1)).endsWith('stage-llama.mjs') ? 1 : 0, stdout: 'host: x86_64-pc-windows-msvc' };
  } }), /failed/);
  assert.equal(commands.length, 3);
});

test('runtime staging failure prevents llama.cpp staging and Tauri packaging without retry', () => {
  let count = 0;
  assert.throws(() => build({
    spawn: (command) => {
      count++;
      return { status: command === 'powershell.exe' ? 1 : 0, stdout: 'host: x86_64-pc-windows-msvc\n' };
    },
    copy: () => assert.fail('staged after runtime failure'),
  }), (error) => {
    assert.match(error.message, /runtime staging failed using powershell.exe/);
    assert.match(error.message, /RHYTHM_POWERSHELL/);
    assert.match(error.cause.message, /powershell.exe failed/);
    return true;
  });
  assert.equal(count, 2);
});

test('runtime staging uses the selected PowerShell executable without a shell or policy overrides', () => {
  const host = 'D:\\PowerShell folder 한글\\pwsh.exe';
  const callsSeen = [];
  build({ env: { RHYTHM_POWERSHELL: host }, spawn: (command, args, options) => {
    assert.equal(options.shell, undefined);
    callsSeen.push([command, ...args]);
    return { status: 0, stdout: 'host: x86_64-pc-windows-msvc\n' };
  } });
  assert.deepEqual(callsSeen[1], [host, '-NoProfile', '-File', join('D:\\test folder 한글', 'scripts', 'stage-vc-runtime.ps1')]);
});

test('a missing selected PowerShell host preserves the cause and does not fall back', () => {
  const missing = Object.assign(new Error('spawn ENOENT'), { code: 'ENOENT' });
  const commands = [];
  assert.throws(() => build({ env: { RHYTHM_POWERSHELL: 'missing-pwsh.exe' }, spawn: (command) => {
    commands.push(command);
    return command === 'rustc' ? { status: 0, stdout: 'host: x86_64-pc-windows-msvc\n' } : { error: missing };
  } }), (error) => {
    assert.match(error.message, /runtime staging failed using missing-pwsh.exe/);
    assert.equal(error.cause, missing);
    return true;
  });
  assert.deepEqual(commands, ['rustc', 'missing-pwsh.exe']);
});

test('default release publishes exactly the installer and its checksum', () => {
  const { copies, files, environments } = build();
  const output = join(resolve('D:\\test folder 한글', 'target'), 'release', 'distribution');
  assert.ok(files.removed.includes(join(resolve('D:\\test folder 한글', 'target'), 'release', 'bundle')));
  assert.deepEqual(copies.at(-1)[1], join(output, 'Rhythm_9.8.7_x64-setup.exe'));
  const checksum = files.written.get(join(output, 'Rhythm_9.8.7_x64-setup.exe.sha256'));
  assert.match(checksum, /^[0-9a-f]{64}  Rhythm_9\.8\.7_x64-setup\.exe\n$/);
  // Builder paths are remapped in the release app compilation.
  assert.match(environments[3].CARGO_ENCODED_RUSTFLAGS, /--remap-path-prefix=C:\\Users\\builder=C:\\home/);
});

test('an unexpected installer set is never published', () => {
  for (const installers of [[], ['Rhythm_9.8.6_x64-setup.exe'], ['Rhythm_9.8.7_x64-setup.exe', 'old.exe']]) {
    assert.throws(() => build({ files: memoryFiles(installers) }), /Expected exactly Rhythm_9\.8\.7_x64-setup\.exe/);
  }
  const { files } = build({ args: ['build', '--debug'] });
  assert.equal(files.written.size, 0);
});

test('the installer template builds without the Rhythm hooks file', () => {
  const read = (path) => readFileSync(new URL(`../${path}`, import.meta.url), 'utf8');
  const template = read('scripts/installer-template.nsi').split(/\r?\n/).map((line) => line.trim());
  const hooks = [...read('scripts/installer-hooks.nsh').matchAll(/^!macro (\w+)/gm)].map(([, name]) => name);
  template.forEach((line, index) => {
    const name = line.match(/^!insertmacro (\w+)$/)?.[1];
    if (hooks.includes(name)) assert.equal(template[index - 1], `!ifmacrodef ${name}`, `unguarded ${name}`);
  });
});

test('every install replaces llama\\cpu after the running-app check', () => {
  const template = readFileSync(new URL('../scripts/installer-template.nsi', import.meta.url), 'utf8');
  const install = template.slice(template.indexOf('Section Install'), template.indexOf('SectionEnd', template.indexOf('Section Install')));
  const check = install.indexOf('!insertmacro CheckIfAppIsRunning');
  const remove = install.indexOf('RMDir /r "$INSTDIR\\llama\\cpu"');
  const copy = install.indexOf('File /a');
  assert.ok(check >= 0 && remove > check && copy > remove, 'llama\\cpu must be removed after the check and before the copy');
});

test('a signing key adds the installer updater signature and embeds the key', () => {
  const env = { TAURI_SIGNING_PRIVATE_KEY: 'disposable-private', RHYTHM_UPDATER_PUBKEY: 'disposable-public' };
  const { calls, copies, environments } = build({ env });
  const config = calls[3].indexOf('--config');
  assert.deepEqual(JSON.parse(calls[3][config + 1]), { bundle: { createUpdaterArtifacts: true }, plugins: { updater: { pubkey: 'disposable-public' } } });
  assert.equal(environments[3].RHYTHM_UPDATER_PUBKEY, 'disposable-public');
  const target = resolve('D:\\test folder 한글', 'target');
  assert.deepEqual(copies.map(([, to]) => to), [
    join(target, 'release', 'distribution', 'Rhythm_9.8.7_x64-setup.exe'),
    join(target, 'release', 'distribution', 'Rhythm_9.8.7_x64-setup.exe.sig'),
  ]);
  assert.equal(copies[1][0], join(target, 'release', 'bundle', 'nsis', 'Rhythm_9.8.7_x64-setup.exe.sig'));
});

test('without a signing key the build requests no updater artifacts', () => {
  const { calls, copies } = build();
  assert.ok(!calls[3].includes('--config'));
  assert.equal(copies.length, 1);
});

test('a half-configured updater key fails before staging', () => {
  for (const env of [{ TAURI_SIGNING_PRIVATE_KEY: 'disposable-private' }, { RHYTHM_UPDATER_PUBKEY: 'disposable-public' }]) {
    const commands = [];
    assert.throws(() => build({ env, spawn: (command) => {
      commands.push(command);
      return { status: 0, stdout: 'host: x86_64-pc-windows-msvc\n' };
    } }), /needs both/);
    assert.deepEqual(commands, ['rustc']);
  }
});

// Tauri applies tauri.windows.conf.json as an RFC 7396 merge patch (objects
// merge key by key), so Windows inherits the base bundle resources.
function mergePatch(target, patch) {
  if (patch === null || typeof patch !== 'object' || Array.isArray(patch)) return patch;
  const result = target !== null && typeof target === 'object' && !Array.isArray(target) ? { ...target } : {};
  for (const [key, value] of Object.entries(patch)) {
    if (value === null) delete result[key];
    else result[key] = mergePatch(result[key], value);
  }
  return result;
}

test('both bundles ship every license notice; NSIS and VC runtime notices are Windows-only', () => {
  const config = (name) => JSON.parse(readFileSync(new URL(`../src-tauri/${name}`, import.meta.url), 'utf8'));
  const base = config('tauri.conf.json');
  const windows = mergePatch(base, config('tauri.windows.conf.json'));
  // The Windows installer bundles the GPUI-only texts with #354 PR 2.
  const gpuiOnly = ['gpui-pre-Apache-2.0.txt', 'gpui-component-Apache-2.0.txt', 'Lucide-ISC.txt'];
  const licenses = readdirSync(new URL('../assets/licenses/', import.meta.url))
    .filter((file) => !gpuiOnly.includes(file)).map((file) => `../assets/licenses/${file}`);
  const windowsOnly = ['../assets/licenses/Tauri-template-MIT.txt', '../assets/licenses/Microsoft-VC-Runtime-NOTICE.txt'];
  const bundled = (resources) => Object.keys(resources).filter((path) => path === '../LICENSE' || path.startsWith('../assets/licenses/')).sort();
  assert.deepEqual(bundled(base.bundle.resources), ['../LICENSE', ...licenses.filter((path) => !windowsOnly.includes(path))].sort());
  assert.deepEqual(bundled(windows.bundle.resources), ['../LICENSE', ...licenses].sort());
  assert.equal(windows.bundle.resources['binaries/llama/'], 'llama/');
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

test('non-production installer build refuses production productName before staging', () => {
  const commands = [];
  const config = JSON.stringify({ identifier: 'io.github.hiyabye.rhythm.validation' });
  assert.throws(() => build({
    args: ['build', '--config', config],
    spawn: (command) => {
      commands.push(command);
      return { status: 0, stdout: 'host: x86_64-pc-windows-msvc\n' };
    },
  }), /distinct productName/);
  assert.deepEqual(commands, ['rustc']);
});

test('non-production --no-bundle build is allowed without overriding productName', () => {
  const config = JSON.stringify({ identifier: 'io.github.hiyabye.rhythm.validation' });
  const { calls, copies } = build({ args: ['build', '--debug', '--no-bundle', '--config', config] });
  assert.equal(calls.length, 4);
  assert.equal(copies.length, 0);
});

test('validation installer with distinct productName publishes under that name', () => {
  const config = JSON.stringify({ identifier: 'io.github.hiyabye.rhythm.validation', productName: 'Rhythm Validation' });
  const { copies, files } = build({
    args: ['build', '--config', config],
    files: memoryFiles(['Rhythm Validation_9.8.7_x64-setup.exe']),
  });
  const output = join(resolve('D:\\test folder 한글', 'target'), 'release', 'distribution');
  assert.equal(copies.at(-1)[1], join(output, 'Rhythm Validation_9.8.7_x64-setup.exe'));
  const checksum = files.written.get(join(output, 'Rhythm Validation_9.8.7_x64-setup.exe.sha256'));
  assert.match(checksum, /^[0-9a-f]{64}  Rhythm Validation_9\.8\.7_x64-setup\.exe\n$/);
});
