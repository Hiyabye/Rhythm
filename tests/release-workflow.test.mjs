import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readdirSync, readFileSync } from 'node:fs';
import { runInNewContext } from 'node:vm';

// A Windows checkout with core.autocrlf converts the workflows to CRLF.
const read = (path) => readFileSync(new URL(`../${path}`, import.meta.url), 'utf8').replace(/\r\n/g, '\n');

test('the release version check also requires the GPUI Cargo version to match', () => {
  const workflow = read('.github/workflows/release.yml');
  const [, script] = workflow.match(/name: Verify tag and version metadata\n[\s\S]*?node <<'NODE'\n([\s\S]*?)\n\s+NODE/);
  function validate(desktopVersion, lockVersion = '3.0.0') {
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
            if (path === 'package-lock.json') return JSON.stringify({ version: lockVersion });
            assert.equal(path, 'apps/desktop/Cargo.toml');
            return '[package]\nversion = "' + desktopVersion + '"\n';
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
  assert.throws(() => validate('0.0.0'), /Tag\/version mismatch: .*rhythm-desktop=0\.0\.0/);
  assert.throws(() => validate('3.0.0', '2.4.1'), /Tag\/version mismatch: .*lock=2\.4\.1/);
  assert.deepEqual(validate('3.0.0'), ['version=3.0.0\n']);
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
  assert.match(desktop, /if: needs\.changes\.outputs\.packaging == 'true'\n\s+run: npm run desktop:build\n/);
});

test('the tag release workflow creates a draft from distribution files only', () => {
  const workflow = read('.github/workflows/release.yml');
  assert.match(workflow, /tags: \['v\*\.\*\.\*'\]/);
  assert.match(workflow, /merge-base --is-ancestor/);
  assert.match(workflow, /refusing to overwrite/);
  assert.match(workflow, /gh release create "\$RELEASE_TAG" release-assets\/\* --draft --verify-tag/);
  assert.doesNotMatch(workflow, /gh release (edit|upload)|--draft=false|--latest/);
  assert.doesNotMatch(workflow, /release\/bundle/);
  assert.equal(workflow.match(/path: target\/release\/distribution\/\*/g)?.length, 2);
  // No OS code signing: Apple credentials never reach this workflow.
  assert.doesNotMatch(workflow, /APPLE_|codesign|notarytool|signtool/);
  // Updater signing secrets reach only the two build steps, in jobs gated
  // by the reviewer-approved `release` environment.
  assert.equal(workflow.match(/secrets\.TAURI_SIGNING_PRIVATE_KEY }}/g)?.length, 2);
  assert.equal(workflow.match(/secrets\.TAURI_SIGNING_PRIVATE_KEY_PASSWORD }}/g)?.length, 2);
  assert.equal(workflow.match(/secrets\./g)?.length, 4);
  assert.equal(workflow.match(/environment: release/g)?.length, 2);
  for (const job of ['desktop', 'windows']) {
    assert.match(workflow, new RegExp(`\\n  ${job}:\\n(    .*\\n)*?    environment: release\\n`), job);
  }
  // Missing secrets fail the release instead of dropping updater files.
  assert.equal(workflow.match(/TAURI_SIGNING_PRIVATE_KEY is not configured/g)?.length, 2);
  // Write access only in the job that creates the release.
  assert.equal(workflow.match(/contents: write/g)?.length, 1);
  assert.match(workflow, /draft-release:[\s\S]*permissions:\s*\n\s*contents: write/);
  // The DMG bundles the pinned llama.cpp build; no worker backend is compiled.
  assert.match(workflow, /name: Build DMG and signed updater archive\n[\s\S]*?npm run desktop:build/);
  assert.doesNotMatch(workflow, /RHYTHM_AI_BACKEND|metaltoolchain/);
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

test('workflows pin every remote action to a full commit SHA', () => {
  // A moved tag must not change what runs next to the release secrets.
  for (const file of readdirSync(new URL('../.github/workflows/', import.meta.url))) {
    const uses = [...read(`.github/workflows/${file}`).matchAll(/uses: (\S+)(.*)/g)];
    assert.ok(uses.length > 0, file);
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
