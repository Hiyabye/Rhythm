import { test } from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { runInNewContext } from 'node:vm';

// A Windows checkout with core.autocrlf converts the workflows to CRLF.
const read = (path) => readFileSync(new URL(`../${path}`, import.meta.url), 'utf8').replace(/\r\n/g, '\n');

test('the release version check requires every version file and lockfile to match', () => {
  const workflow = read('.github/workflows/release.yml');
  const [, script] = workflow.match(/name: Verify tag and version metadata\n[\s\S]*?node <<'NODE'\n([\s\S]*?)\n\s+NODE/);
  function validate({ desktop = '3.0.0', lock = '3.0.0', lockRoot = '3.0.0', cargoLock = '3.0.0' } = {}) {
    const output = [];
    const version = '3.0.0';
    runInNewContext(script, {
      process: { env: { RELEASE_TAG: 'v' + version, GITHUB_OUTPUT: 'output' } },
      console: { log() {} },
      require(name) {
        assert.equal(name, 'node:fs');
        return {
          readFileSync(path) {
            if (path === 'package.json') return JSON.stringify({ version });
            if (path === 'package-lock.json') {
              return JSON.stringify({ version: lock, packages: { '': { name: 'rhythm', version: lockRoot } } });
            }
            if (path === 'Cargo.lock') {
              // rhythm-core comes first and must not be mistaken for the app.
              return '[[package]]\nname = "rhythm-core"\nversion = "0.0.0"\n\n'
                + '[[package]]\nname = "rhythm"\nversion = "' + cargoLock + '"\ndependencies = [\n]\n';
            }
            assert.equal(path, 'apps/desktop/Cargo.toml');
            return '[package]\nversion = "' + desktop + '"\n';
          },
          appendFileSync(path, value) {
            assert.equal(path, 'output');
            output.push(value);
          },
        };
      },
    });
    return output;
  }
  assert.throws(() => validate({ desktop: '0.0.0' }), /Tag\/version mismatch: .*rhythm=0\.0\.0/);
  assert.throws(() => validate({ lock: '2.4.1' }), /Tag\/version mismatch: .*lock=2\.4\.1/);
  assert.throws(() => validate({ lockRoot: '2.4.1' }), /Tag\/version mismatch: .*lock root=2\.4\.1/);
  assert.throws(() => validate({ cargoLock: '2.4.1' }), /Tag\/version mismatch: .*Cargo\.lock=2\.4\.1/);
  assert.deepEqual(validate(), ['version=3.0.0\n']);
});

test('the committed version files pass the release version check for their own tag', () => {
  const workflow = read('.github/workflows/release.yml');
  const [, script] = workflow.match(/name: Verify tag and version metadata\n[\s\S]*?node <<'NODE'\n([\s\S]*?)\n\s+NODE/);
  const version = JSON.parse(read('package.json')).version;
  const output = [];
  runInNewContext(script, {
    process: { env: { RELEASE_TAG: 'v' + version, GITHUB_OUTPUT: 'output' } },
    console: { log() {} },
    require(name) {
      assert.equal(name, 'node:fs');
      return {
        readFileSync: (path) => read(path),
        appendFileSync(path, value) {
          assert.equal(path, 'output');
          output.push(value);
        },
      };
    },
  });
  assert.deepEqual(output, [`version=${version}\n`]);
});

test('the Node CI job runs both script suites', () => {
  const workflow = read('.github/workflows/ci.yml');
  const job = workflow.split('\n  node:\n')[1].split('\n  worker:\n')[0];
  assert.match(job, /needs\.changes\.outputs\.node == 'true'/);
  assert.match(job, /run: npm run test:desktop/);
  assert.match(job, /run: npm run test:release/);
});

test('macOS CI exercises the full DMG build when packaging inputs changed', () => {
  const workflow = read('.github/workflows/ci.yml');
  const desktop = workflow.split('\n  desktop:\n')[1].split('\n  windows:\n')[0];
  assert.match(desktop, /if: needs\.changes\.outputs\.packaging == 'true'\n\s+env:\n\s+RHYTHM_VALIDATION_BUILD: '1'\n\s+run: npm run desktop:build\n/);
});

// Steps of one job, keyed by name, from the job's `steps:` list.
function steps(workflow, job) {
  const body = workflow.split(`\n  ${job}:\n`)[1].split(/\n  [\w-]+:\n/)[0];
  return Object.fromEntries(body.split('\n      - ').slice(1)
    .map((step) => [step.match(/^name: (.+)$/m)?.[1] ?? step.split('\n')[0], step]));
}

test('CI builds stay validation builds, set on the build steps only', () => {
  const workflow = read('.github/workflows/ci.yml');
  for (const [job, name] of [['desktop', 'Build macOS app and DMG'], ['windows', 'Build unsigned NSIS installer (no publish)'],
    ['linux', 'Build validation AppImage (no publish)']]) {
    const step = steps(workflow, job)[name];
    assert.match(step, /\n        env:\n          RHYTHM_VALIDATION_BUILD: '1'\n        run: /, job);
    // The job env must stay identical to release.yml's for the shared cache.
    const jobEnv = workflow.split(`\n  ${job}:\n`)[1].split('\n    steps:\n')[0];
    assert.doesNotMatch(jobEnv, /RHYTHM_VALIDATION_BUILD/, job);
  }
  assert.equal(workflow.match(/RHYTHM_VALIDATION_BUILD/g)?.length, 3);
  // The install checks expect the validation app the switch built.
  assert.match(steps(workflow, 'windows')['Check validation installer and uninstaller'], /run: \.\/scripts\/ci-install-check\.ps1/);
  assert.match(steps(workflow, 'linux')["Check the validation AppImage's libraries"], /--appimage-extract/);
});

test('the release refuses the validation switch and checks the production identity', (t) => {
  const workflow = read('.github/workflows/release.yml');
  const macos = steps(workflow, 'desktop');
  const windows = steps(workflow, 'windows');
  const linux = steps(workflow, 'linux');
  const macBuild = macos['Build DMG and signed updater archive'];
  const windowsBuild = windows['Build NSIS installer and its updater signature'];
  const linuxBuild = linux['Build AppImage and its updater signature'];
  // Checked inside the build steps, so an env set at any level or through
  // GITHUB_ENV is seen; the workflow never sets the switch itself.
  assert.match(macBuild, /if \[ -n "\$\{RHYTHM_VALIDATION_BUILD\+set\}" \]; then [^\n]+; exit 1; fi\n[\s\S]*npm run desktop:build/);
  assert.match(windowsBuild, /if \(Test-Path Env:RHYTHM_VALIDATION_BUILD\) \{ throw [^\n]+\}\n[\s\S]*npm run desktop:build/);
  const script = (step) => step.split('\n        run: |\n')[1].split('npm run desktop:build')[0];
  assert.equal(script(linuxBuild), script(macBuild));
  assert.equal(workflow.match(/RHYTHM_VALIDATION_BUILD/g)?.length, 6);
  assert.doesNotMatch(workflow, /RHYTHM_VALIDATION_BUILD(:|=)/);

  const dmg = macos['Check the DMG holds the production app'];
  assert.match(dmg, /hdiutil attach [^\n]+ "target\/release\/distribution\/Rhythm_\$\{RELEASE_VERSION\}_aarch64\.dmg"\n/);
  assert.match(dmg, /plutil -extract CFBundleIdentifier raw "\$mount\/Rhythm\.app\/Contents\/Info\.plist"/);
  assert.match(dmg, /if \[\[ "\$identifier" != 'io\.github\.hiyabye\.rhythm' \]\]; then\n[^\n]+\n\s+exit 1/);
  // The updater archive check keeps its production defaults (Rhythm.app, io.github.hiyabye.rhythm).
  assert.match(macos['Verify updater signature and bundle contents'], /verify-update\.mjs bundle --archive target\/release\/distribution\/Rhythm\.app\.tar\.gz --version "\$RELEASE_VERSION"\n/);
  assert.doesNotMatch(workflow, /--app-name|--identifier/);
  const installer = windows['Check the installer holds the production app'];
  assert.match(installer, /"target\/release\/distribution\/Rhythm_\$\(\$env:RELEASE_VERSION\)_x64-setup\.exe", 'target\/release\/rhythm\.exe'/);
  assert.match(installer, /VersionInfo\.ProductName\n\s+if \(\$product -cne 'Rhythm'\) \{ throw/);
  const image = linux['Check the AppImage holds the production app'];
  assert.match(image, /if \[\[ "\$entries" != 'io\.github\.hiyabye\.rhythm\.desktop' \]\]; then\n[^\n]+\n\s+exit 1/);
  assert.match(image, /grep -qx 'Name=Rhythm' io\.github\.hiyabye\.rhythm\.desktop\n/);
  assert.match(image, /grep -qx "X-AppImage-Version=\$\{RELEASE_VERSION\}" io\.github\.hiyabye\.rhythm\.desktop\n/);
  assert.match(image, /grep -q "\$PWD\/usr\/bin\/\.\.\/lib\/libssl\.so\.3" app\.ldd\n/);
  assert.match(image, /grep -q "\$PWD\/usr\/share\/rhythm\/llama\/cpu\/libssl\.so\.3" llama\.ldd\n/);
  assert.match(image, /\n\s+! grep 'not found' app\.ldd llama\.ldd\n?$/);

  // Run the macOS refusal itself with npm stubbed out.
  if (process.platform === 'win32') return t.skip('POSIX shell');
  const run = macBuild.split('\n        run: |\n')[1].replace(/^ {10}/gm, '');
  const shell = (env) => spawnSync('bash', ['-c', run], {
    encoding: 'utf8',
    env: { PATH: process.env.PATH, RHYTHM_UPDATER_PRIVATE_KEY: 'key', RHYTHM_UPDATER_PUBKEY: 'key', ...env },
  });
  const stub = mkdtempSync(join(tmpdir(), 'rhythm-release-step-'));
  t.after(() => rmSync(stub, { recursive: true, force: true }));
  writeFileSync(join(stub, 'npm'), '#!/bin/sh\necho "npm $*"\n', { mode: 0o755 });
  const path = stub + ':' + process.env.PATH;
  for (const value of ['1', '', '0']) {
    const refused = shell({ PATH: path, RHYTHM_VALIDATION_BUILD: value });
    assert.equal(refused.status, 1, JSON.stringify(value));
    assert.match(refused.stdout, /RHYTHM_VALIDATION_BUILD is set/);
    assert.doesNotMatch(refused.stdout, /npm run/);
  }
  const built = shell({ PATH: path });
  assert.equal(built.status, 0, built.stderr);
  assert.equal(built.stdout, 'npm run desktop:build\n');
});

test('the tag release workflow creates a draft from distribution files only', () => {
  const workflow = read('.github/workflows/release.yml');
  assert.match(workflow, /tags: \['v\*\.\*\.\*'\]/);
  assert.match(workflow, /merge-base --is-ancestor/);
  assert.match(workflow, /refusing to overwrite/);
  assert.match(workflow, /gh release create "\$RELEASE_TAG" release-assets\/\* --draft --verify-tag/);
  assert.doesNotMatch(workflow, /gh release (edit|upload)|--draft=false|--latest/);
  assert.doesNotMatch(workflow, /release\/bundle/);
  assert.equal(workflow.match(/path: target\/release\/distribution\/\*/g)?.length, 3);
  // No OS code signing: Apple credentials never reach this workflow.
  assert.doesNotMatch(workflow, /APPLE_|codesign|notarytool|signtool/);
  // Updater signing secrets reach only the three build steps, in jobs gated
  // by the reviewer-approved `release` environment.
  // The stored secrets carry the variables' names; the old TAURI_SIGNING_*
  // secrets were deleted after v3.3.0 signed with these (2026-12-14).
  assert.equal(workflow.match(/RHYTHM_UPDATER_PRIVATE_KEY: \$\{\{ secrets\.RHYTHM_UPDATER_PRIVATE_KEY }}/g)?.length, 3);
  assert.equal(workflow.match(/RHYTHM_UPDATER_PRIVATE_KEY_PASSWORD: \$\{\{ secrets\.RHYTHM_UPDATER_PRIVATE_KEY_PASSWORD }}/g)?.length, 3);
  assert.equal(workflow.match(/secrets\./g)?.length, 6);
  assert.doesNotMatch(workflow, /TAURI_/);
  assert.equal(workflow.match(/environment: release/g)?.length, 3);
  for (const job of ['desktop', 'windows', 'linux']) {
    assert.match(workflow, new RegExp(`\\n  ${job}:\\n(    .*\\n)*?    environment: release\\n`), job);
  }
  // Missing secrets fail the release instead of dropping updater files.
  assert.equal(workflow.match(/RHYTHM_UPDATER_PRIVATE_KEY secret is not configured/g)?.length, 3);
  // The draft waits for every platform and publishes exactly their files.
  assert.match(workflow, /needs: \[validate, desktop, windows, linux\]/);
  assert.match(workflow, /"Rhythm_\$\{RELEASE_VERSION\}_x86_64\.AppImage" \\\n\s+"Rhythm_\$\{RELEASE_VERSION\}_x86_64\.AppImage\.sha256" \\\n\s+"Rhythm_\$\{RELEASE_VERSION\}_x86_64\.AppImage\.sig" \| sort\)"/);
  // Write access only in the job that creates the release.
  assert.equal(workflow.match(/contents: write/g)?.length, 1);
  assert.match(workflow, /draft-release:[\s\S]*permissions:\s*\n\s*contents: write/);
  // The DMG bundles the pinned llama.cpp build; no worker backend is compiled.
  assert.match(workflow, /name: Build DMG and signed updater archive\n[\s\S]*?npm run desktop:build/);
  assert.doesNotMatch(workflow, /RHYTHM_AI_BACKEND|metaltoolchain/);
});

test('release jobs run where and how their CI jobs run, so they share the cache', () => {
  const ci = read('.github/workflows/ci.yml');
  const release = read('.github/workflows/release.yml');
  const job = (workflow, id) => workflow.split(`\n  ${id}:\n`)[1].split('\n    steps:\n')[0];
  const env = (workflow, id) => job(workflow, id).split('\n    env:\n')[1]?.split(/\n    \w/)[0]
    .split('\n').filter((line) => !line.trim().startsWith('#')).join('\n');
  const runner = (workflow, id) => job(workflow, id).match(/runs-on: (\S+)/)[1];
  for (const id of ['desktop', 'windows', 'linux']) {
    assert.ok(env(ci, id), id);
    assert.equal(env(release, id), env(ci, id), id);
    assert.equal(runner(release, id), runner(ci, id), id);
  }
});

test('the release installs the Linux system packages CI builds with', () => {
  // A package CI has but the release lacks would fail only the tagged build.
  const install = (path) => {
    const step = steps(read(path), 'linux')['Install system libraries'];
    assert.ok(step, path);
    // The steps helper leaves the next step's comment at the end.
    return step.split('\n        run: |\n')[1].replace(/\n\s*#.*/g, '');
  };
  assert.match(install('.github/workflows/ci.yml'), /apt-get install -y --no-install-recommends /);
  assert.equal(install('.github/workflows/release.yml'), install('.github/workflows/ci.yml'));
});

test('CI and the release share the Windows build tools, which install no GPU toolchain', () => {
  for (const path of ['.github/workflows/ci.yml', '.github/workflows/release.yml']) {
    const workflow = read(path);
    assert.match(workflow, /uses: \.\/\.github\/actions\/windows-build-tools/, path);
    assert.doesNotMatch(workflow, /vulkansdk-windows|LLVM-.*-win64|CMAKE_/, path);
  }
  assert.doesNotMatch(read('.github/actions/windows-build-tools/action.yml'), /vulkan|llvm|libclang|ninja/i);
});

test('vendored notification cancellation tests run only in macOS CI', () => {
  const workflow = read('.github/workflows/ci.yml');
  const desktop = workflow.split('\n  desktop:\n')[1].split('\n  windows:\n')[0];
  const windows = workflow.split('\n  windows:\n')[1];
  assert.match(desktop, /runs-on: macos-15/);
  assert.match(desktop, /run: cargo test --locked -p mac-usernotifications --lib send::tests\n/);
  assert.doesNotMatch(windows, /-p mac-usernotifications/);
  assert.equal(workflow.match(/cargo test --locked -p mac-usernotifications --lib send::tests/g)?.length, 1);
});

test('the required CI gate waits for every other CI job', () => {
  const workflow = read('.github/workflows/ci.yml');
  const jobs = [...workflow.split('\njobs:\n')[1].matchAll(/^  ([\w-]+):$/gm)].map((match) => match[1]);
  const gate = workflow.split('\n  ci-ok:\n')[1];
  assert.match(gate, /name: CI passed\n/);
  assert.match(gate, /if: always\(\)\n/);
  const needs = gate.match(/needs: \[(.*)\]/)[1].split(', ');
  assert.deepEqual(needs.sort(), jobs.filter((job) => job !== 'ci-ok').sort());
});

test('release.yml is the only publishing workflow', () => {
  const workflows = readdirSync(new URL('../.github/workflows/', import.meta.url)).sort();
  assert.deepEqual(workflows, ['ci.yml', 'copilot-setup-steps.yml', 'release.yml']);
  // The cloud agent setup only reads: no secrets, write access or environments.
  const setup = read('.github/workflows/copilot-setup-steps.yml');
  assert.match(setup, /permissions:\n  contents: read\n/);
  assert.doesNotMatch(setup, /secrets\.|: write|environment:/);
});

test('workflows and local actions pin every remote action to a full commit SHA', () => {
  // A moved tag must not change what runs next to the release secrets.
  const workflows = readdirSync(new URL('../.github/workflows/', import.meta.url)).map((name) => `.github/workflows/${name}`);
  // Composite actions run inside the release jobs too, though they may use no remote action.
  const actions = readdirSync(new URL('../.github/actions/', import.meta.url)).map((name) => `.github/actions/${name}/action.yml`);
  for (const file of [...workflows, ...actions]) {
    const uses = [...read(file).matchAll(/uses: (\S+)(.*)/g)];
    if (workflows.includes(file)) assert.ok(uses.length > 0, file);
    for (const [, action, rest] of uses) {
      if (action.startsWith('./')) continue;
      assert.match(action, /^[\w.-]+\/[\w.-]+@[0-9a-f]{40}$/, `${file}: ${action}`);
      // The version comment is what Dependabot reads and updates.
      assert.match(rest, /^ # \S+$/, `${file}: ${action}`);
    }
  }
});

test('every tests/*.test.mjs file runs in a package.json test script', () => {
  const { scripts } = JSON.parse(read('package.json'));
  const commands = scripts['test:desktop'] + ' ' + scripts['test:release'];
  const tests = readdirSync(new URL('../tests/', import.meta.url)).filter((file) => file.endsWith('.test.mjs'));
  assert.ok(tests.length > 0);
  for (const file of tests) assert.ok(commands.includes(file), `${file} is in no test script`);
});
