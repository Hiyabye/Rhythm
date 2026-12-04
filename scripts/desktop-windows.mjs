import { spawnSync } from 'node:child_process';
import {
  copyFileSync, cpSync, lstatSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, renameSync,
  rmSync, statSync, writeFileSync,
} from 'node:fs';
import { homedir } from 'node:os';
import { join, resolve } from 'node:path';
import {
  checkBinaryIdentity, describeIdentity, hasUpdaterKeys, identityKind, packageIdentity, requireTargetDir,
  withoutUpdaterSecrets,
} from './desktop-package.mjs';
import { windowsLicenses } from './licenses.mjs';
import { checksumLine, remapFlags } from './release-common.mjs';
import { signUpdateFile } from './sign-update.mjs';
import { stageNsis } from './stage-nsis.mjs';

const vcRuntime = ['msvcp140.dll', 'vcruntime140.dll', 'vcruntime140_1.dll'];
const msvcHost = 'x86_64-pc-windows-msvc';

function installerResources(cwd, profileDir, llama, vc) {
  const resources = [
    ['rhythm.exe', join(profileDir, 'rhythm.exe')],
    ...vcRuntime.map((name) => [name, join(vc, name)]),
    ...[...windowsLicenses].map(([name, source]) => ['licenses\\' + name, join(cwd, source)]),
  ];
  function walk(source, destination) {
    for (const name of readdirSync(source).sort()) {
      const path = join(source, name);
      const target = destination + '\\' + name;
      const entry = lstatSync(path);
      if (entry.isDirectory()) walk(path, target);
      else if (entry.isFile()) resources.push([target, path]);
      else throw new Error('Expected a staged llama.cpp file or directory: ' + path);
    }
  }
  walk(llama, 'llama');
  return resources;
}

function installerInclude(cwd, resources) {
  const directories = new Set();
  for (const [target] of resources) {
    let last = target.lastIndexOf('\\');
    while (last !== -1) {
      directories.add(target.slice(0, last));
      last = target.lastIndexOf('\\', last - 1);
    }
  }
  const folder = [...directories].sort();
  // NSIS expands preprocessor references even inside quotes. Only the
  // generated runtime paths use dollar escapes.
  const literal = (value) => {
    if (/["\r\n]|\$\{/.test(value)) throw new Error('Unsupported NSIS file path: ' + value);
    return value;
  };
  const runtime = (value) => literal(value).replaceAll('$', () => '$$');
  return [
    '!macro RhythmLanguages',
    ...['Korean', 'English'].flatMap((language) => [
      '  !insertmacro MUI_LANGUAGE "' + language + '"',
      '  !include "' + literal(join(cwd, 'scripts', 'nsis', language + '.nsh')) + '"',
    ]),
    '!macroend',
    '',
    '!macro RhythmInstallFiles',
    ...folder.map((dir) => '  CreateDirectory "$INSTDIR\\' + runtime(dir) + '"'),
    ...resources.map(([target, source]) => '  File /a "/oname=' + runtime(target) + '" "' + literal(source) + '"'),
    '!macroend',
    '',
    '!macro RhythmUninstallFiles',
    ...resources.map(([target]) => '  Delete "$INSTDIR\\' + runtime(target) + '"'),
    ...folder.reverse().map((dir) => '  RMDir /REBOOTOK "$INSTDIR\\' + runtime(dir) + '"'),
    '!macroend',
    '',
  ].join('\n');
}

function publishInstaller(installer, name, version, distribution, updaterEnv) {
  const pending = mkdtempSync(distribution + '-');
  try {
    const finalInstaller = join(pending, name);
    copyFileSync(installer, finalInstaller);
    const { digest, text } = checksumLine(name, readFileSync(finalInstaller));
    writeFileSync(join(pending, name + '.sha256'), text);
    const files = [name, name + '.sha256 (' + digest + ')'];
    if (updaterEnv) {
      signUpdateFile(finalInstaller, version, updaterEnv);
      files.push(name + '.sig');
    }
    renameSync(pending, distribution);
    console.log('Distribution files in ' + distribution + ':\n  ' + files.join('\n  '));
  } finally {
    rmSync(pending, { recursive: true, force: true });
  }
}

export async function desktop({ platform = process.platform, arch = process.arch, env = process.env,
  args = process.argv.slice(2), cwd = process.cwd(), spawn = spawnSync,
  home = homedir(), stage = stageNsis, log = console.log } = {}) {
  const [mode = 'dev', ...extra] = args;
  if (mode !== 'dev' && mode !== 'build') throw new Error('Unknown Windows desktop mode: ' + mode);
  const release = mode === 'build' && !extra.includes('--debug');
  const bundle = mode === 'build' && !extra.includes('--no-bundle');
  const targetDir = resolve(cwd, 'target');
  const profileDir = join(targetDir, release ? 'release' : 'debug');
  const distribution = release && bundle ? join(profileDir, 'distribution') : undefined;
  if (mode === 'build') {
    const unknown = extra.find((arg) => arg !== '--debug' && arg !== '--no-bundle');
    if (unknown !== undefined) throw new Error('Unknown Windows build flag: ' + unknown);
  }
  // Invalidate the previous result even if preflight or staging fails.
  if (distribution) rmSync(distribution, { recursive: true, force: true });
  const updaterEnv = distribution && hasUpdaterKeys(env) ? env : undefined;
  // Cargo reads the same switch from this environment (build.rs).
  const kind = identityKind(release, env);
  const childEnv = withoutUpdaterSecrets(env);
  if (platform !== 'win32' || arch !== 'x64') throw new Error('Rhythm Windows builds require Windows 11 x64.');
  const flags = [env.RUSTFLAGS, env.CARGO_ENCODED_RUSTFLAGS, env.CARGO_BUILD_RUSTFLAGS,
    env.CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS].filter(Boolean).join(' ');
  if (/target-cpu\s*=\s*native/.test(flags)) throw new Error('Portable Windows releases cannot use target-cpu=native.');

  function run(command, argv, { capture = false, commandEnv = childEnv } = {}) {
    const result = spawn(command, argv, {
      cwd, env: commandEnv, windowsHide: true, stdio: capture ? 'pipe' : 'inherit', encoding: 'utf8',
    });
    if (result.error) throw result.error;
    if (result.status !== 0) {
      const stderr = capture ? result.stderr?.trim() : '';
      throw new Error(command + ' failed (' + (result.signal ?? result.status) + ').' + (stderr ? '\n' + stderr : ''));
    }
    return result;
  }
  const host = run('rustc', ['-vV'], { capture: true }).stdout.match(/^host: (.+)$/m)?.[1]?.trim();
  if (host !== msvcHost) throw new Error('Install the ' + msvcHost + ' Rust toolchain.');
  const metadata = run('cargo', ['metadata', '--no-deps', '--format-version', '1', '--locked'], { capture: true });
  const { target_directory: cargoTargetDir, packages } = JSON.parse(metadata.stdout);
  requireTargetDir(cargoTargetDir, targetDir, 'Windows');
  const identity = packageIdentity(packages, kind);
  log(describeIdentity(identity));
  if (bundle) {
    // packageIdentity keeps the validation identifier apart from production.
    const { identifier, productName, version } = identity;
    if (/[<>"|?*$]|[ .]$/.test(productName) || identifier.toLowerCase() === productName.toLowerCase() ||
        !/^\d+\.\d+\.\d+$/.test(version)) {
      throw new Error('Windows installer metadata requires a Windows product name distinct from its profile and a plain X.Y.Z version.');
    }
  }

  const powershell = env.RHYTHM_POWERSHELL || 'powershell.exe';
  try {
    run(powershell, ['-NoProfile', '-File', join(cwd, 'scripts', 'stage-vc-runtime.ps1')]);
  } catch (cause) {
    throw new Error('Microsoft VC runtime staging failed using ' + powershell +
      '. Set RHYTHM_POWERSHELL to the intended PowerShell executable if needed. The selected host\'s execution policy is unchanged.', { cause });
  }
  // The llama.cpp DLLs need the VC runtime staged above beside the build.
  run(process.execPath, [join(cwd, 'scripts', 'stage-llama.mjs')]);
  const llama = join(cwd, 'apps', 'desktop', 'binaries', 'llama');
  const vc = join(cwd, 'apps', 'desktop', 'binaries', 'vc-runtime');
  if (mode === 'dev') {
    const destination = join(profileDir, 'llama');
    rmSync(destination, { recursive: true, force: true });
    mkdirSync(profileDir, { recursive: true });
    cpSync(llama, destination, { recursive: true });
    for (const name of vcRuntime) copyFileSync(join(vc, name), join(profileDir, name));
    run('cargo', ['run', '--locked', '-p', 'rhythm', '--', ...extra]);
    return;
  }

  const commandEnv = release ? remapFlags(childEnv, [
    [home, 'C:\\home'],
    [childEnv.CARGO_HOME ?? join(home, '.cargo'), 'C:\\cargo'],
    [resolve(cwd), 'C:\\rhythm'],
  ]) : childEnv;
  run('cargo', ['build', '--locked', ...(release ? ['--release'] : []), '-p', 'rhythm'], { commandEnv });
  checkBinaryIdentity(join(profileDir, 'rhythm.exe'), identity);
  if (!bundle) return;

  const { identifier, productName, version } = identity;
  const name = productName + '_' + version + '_x64-setup.exe';
  const scratch = mkdtempSync(join(profileDir, 'nsis-'));
  try {
    const makensis = await stage({ cwd, extractDir: scratch, env: childEnv, run });
    const resources = installerResources(cwd, profileDir, llama, vc);
    const include = join(scratch, 'files.nsh');
    writeFileSync(include, '\uFEFF' + installerInclude(cwd, resources));
    const output = join(scratch, name);
    const defines = {
      BUNDLEID: identifier,
      PRODUCTNAME: productName,
      MANUFACTURER: identifier.split('.')[1] ?? identifier,
      VERSION: version,
      INSTALLMODE: 'currentUser',
      OUTFILE: output,
      FILES_INCLUDE: include,
      ESTIMATEDSIZE: Math.floor(resources.reduce((bytes, [, source]) => bytes + statSync(source).size, 0) / 1024),
    };
    run(makensis, ['-INPUTCHARSET', 'UTF8', '-OUTPUTCHARSET', 'UTF8',
      ...Object.entries(defines).map(([key, value]) => '/D' + key + '=' + value),
      join(cwd, 'scripts', 'installer-template.nsi')]);
    if (distribution) {
      publishInstaller(output, name, version, distribution, updaterEnv);
    } else {
      const installerDir = join(profileDir, 'bundle', 'nsis');
      mkdirSync(installerDir, { recursive: true });
      copyFileSync(output, join(installerDir, name));
    }
  } finally {
    rmSync(scratch, { recursive: true, force: true });
  }
}
