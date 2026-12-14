import { test } from 'node:test';
import assert from 'node:assert/strict';
import { mkdtempSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { classify } from '../scripts/ci-changes.mjs';

const none = { node: false, rust: false, packaging: false, worker: false, meal_ocr: false };
const all = { node: true, rust: true, packaging: true, worker: true, meal_ocr: true };

test('documentation-only changes run no jobs', () => {
  assert.deepEqual(classify(['README.md', 'AGENTS.md', 'docs/ROADMAP.md', 'PRODUCT.md']), none);
});

test('markdown never runs the Rust or packaging jobs', () => {
  assert.deepEqual(classify(['crates/sources/src/certificates/README.md', 'crates/sources/src/fixtures/README.md']), none);
  // Still a Node input: tests/ and scripts/ hold Node test inputs.
  assert.deepEqual(classify(['scripts/NOTES.md']), { ...none, node: true });
  // A real Rust change in the same diff still runs Rust.
  assert.deepEqual(classify(['crates/sources/src/fixtures/README.md', 'apps/desktop/src/main.rs']), { ...none, rust: true });
  // Except the agent skill, which the app compiles in with include_str!.
  assert.deepEqual(classify(['apps/desktop/src/cli/skill/SKILL.md']), { ...none, rust: true });
});

test('each area selects only its own jobs', () => {
  assert.deepEqual(classify(['tests/desktop.test.mjs']), { ...none, node: true });
  for (const file of ['package.json', 'package-lock.json']) {
    assert.deepEqual(classify([file]), { ...none, node: true, packaging: true }, file);
  }
  assert.deepEqual(classify(['vendor/mac-usernotifications/src/lib.rs']), { ...none, rust: true });
  assert.deepEqual(classify(['vendor/mac-usernotifications/Cargo.toml']), { ...none, rust: true });
  assert.deepEqual(classify(['vendor/gpui-component/src/time/calendar.rs']), { ...none, rust: true });
  assert.deepEqual(classify(['vendor/gpui-component/locales/ui.yml']), { ...none, rust: true });
  assert.deepEqual(classify(['vendor/gpui-component/README.md']), none);
  assert.deepEqual(classify(['crates/sources/src/parser.rs']), { ...none, rust: true });
  // GPUI source changes run the Rust jobs; its manifest also affects the package.
  assert.deepEqual(classify(['apps/desktop/src/main.rs']), { ...none, rust: true });
  // The app's tests check the uninstaller's call to it.
  assert.deepEqual(classify(['scripts/installer-template.nsi']), { ...none, node: true, rust: true, packaging: true });
  assert.deepEqual(classify(['apps/desktop/README.md']), none);
  // apps/desktop's theme test reads the design sidecar.
  assert.deepEqual(classify(['.impeccable/design.json']), { ...none, rust: true });
  assert.deepEqual(classify(['crates/sources/src/fixtures/main-detail.json']), { ...none, rust: true });
  assert.deepEqual(classify(['crates/sources/Cargo.toml']), { ...none, rust: true, packaging: true });
  // The release version check test reads the app's manifest and the lockfile.
  assert.deepEqual(classify(['apps/desktop/Cargo.toml']), { ...none, node: true, rust: true, packaging: true });
  assert.deepEqual(classify(['Cargo.lock']), { ...none, node: true, rust: true, packaging: true });
  assert.deepEqual(classify(['Cargo.toml']), { ...none, rust: true, packaging: true });
  assert.deepEqual(classify(['scripts/desktop.mjs']), { ...none, node: true, packaging: true });
  assert.deepEqual(classify(['LICENSE']), { ...none, node: true, packaging: true });
  assert.deepEqual(classify(['assets/licenses/jiff-MIT.txt']), { ...none, node: true, packaging: true });
  assert.deepEqual(classify(['assets/licenses/Lucide-ISC.txt']), { ...none, node: true, packaging: true });
  assert.equal(classify(['rust-toolchain.toml']).rust, true);
  for (const file of ['worker/src/index.ts', 'worker/test/index.test.mjs', 'worker/package-lock.json', 'worker/wrangler.toml']) {
    assert.deepEqual(classify([file]), { ...none, worker: true }, file);
  }
  // The collector's Rust tests read meal_ocr.py's version, so the OCR step
  // runs both its own job and the Rust jobs.
  for (const file of ['crates/collector/meal-ocr/meal_ocr.py', 'crates/collector/meal-ocr/requirements.lock']) {
    assert.deepEqual(classify([file]), { ...none, rust: true, meal_ocr: true }, file);
  }
  assert.deepEqual(classify(['crates/collector/src/meals.rs']), { ...none, rust: true });
});

test('Node test fixtures read by Rust tests also run the Rust jobs', () => {
  for (const file of ['tests/fixtures/updater-signing/payload.txt',
    'tests/fixtures/updater-signing/payload.txt.sig', 'tests/fixtures/updater-signing/disposable.key.pub']) {
    assert.deepEqual(classify([file]), { ...none, node: true, rust: true }, file);
  }
  // Windows CI runs its PowerShell scripts before the Rust tests.
  assert.equal(classify(['scripts/stage-vc-runtime.ps1']).rust, true);
  for (const file of ['scripts/stage-llama.mjs', 'scripts/llama-cpp.json']) {
    assert.deepEqual(classify([file]), { ...none, node: true, rust: true, packaging: true }, file);
  }
});

test('every module of the llama.cpp staging that Rust CI runs also runs the Rust jobs', () => {
  const modules = new Set();
  const pending = ['stage-llama.mjs'];
  while (pending.length) {
    const name = pending.pop();
    if (modules.has(name)) continue;
    modules.add(name);
    const source = readFileSync(new URL('../scripts/' + name, import.meta.url), 'utf8');
    // Static imports, re-exports and dynamic import() of a sibling module.
    for (const [, , local] of source.matchAll(/(?:\bfrom|\bimport\s*\()\s*(['"])\.\/([\w.-]+\.mjs)\1/g)) pending.push(local);
  }
  assert.ok(modules.size > 1);
  for (const name of modules) assert.equal(classify(['scripts/' + name]).rust, true, name);
});

test('Windows executable resources and installer inputs run packaging', () => {
  for (const file of ['apps/desktop/build.rs', 'apps/desktop/src/identity.rs', 'apps/desktop/windows.rc',
    'assets/icons/32x32.png', 'assets/icons/tray-template.png']) {
    assert.deepEqual(classify([file]), { ...none, rust: true, packaging: true }, file);
  }
  // The installer test checks that its icon and sidebar exist.
  assert.deepEqual(classify(['assets/icons/icon.ico']), { ...none, node: true, rust: true, packaging: true });
  assert.deepEqual(classify(['assets/icons/installer-sidebar.bmp']), { ...none, node: true, packaging: true });
  assert.deepEqual(classify(['assets/icons/icon.icns']), { ...none, packaging: true });
  for (const file of ['scripts/stage-nsis.mjs', 'scripts/nsis/process.nsh', 'scripts/nsis/Korean.nsh']) {
    assert.deepEqual(classify([file]), { ...none, node: true, packaging: true }, file);
  }
});

test('workflow changes and unknown change sets run everything', () => {
  assert.deepEqual(classify(['.github/workflows/ci.yml']), all);
  assert.deepEqual(classify(['.github/actions/windows-build-tools/action.yml']), all);
  assert.deepEqual(classify(null), all);
});

test('issue and pull request templates and the Dependabot config run nothing', () => {
  assert.deepEqual(classify(['.github/pull_request_template.md', '.github/ISSUE_TEMPLATE/task.yml', '.github/dependabot.yml']), none);
});

test('pull requests never build packages', () => {
  assert.deepEqual(classify(['Cargo.lock'], { pullRequest: true }), { ...none, node: true, rust: true });
  assert.deepEqual(classify(null, { pullRequest: true }), { ...all, packaging: false });
});

const script = join(dirname(fileURLToPath(import.meta.url)), '..', 'scripts', 'ci-changes.mjs');
function run(cwd, env) {
  const output = join(cwd, 'github-output');
  writeFileSync(output, '');
  execFileSync(process.execPath, [script], { cwd, env: { ...process.env, GITHUB_OUTPUT: output, ...env }, stdio: 'pipe' });
  return Object.fromEntries(readFileSync(output, 'utf8').trim().split('\n').map((line) => {
    const [name, value] = line.split('=');
    return [name, value === 'true'];
  }));
}

test('pull requests diff the merge commit against the current base, not older base history', () => {
  const root = mkdtempSync(join(tmpdir(), 'rhythm-ci-changes-'));
  try {
    const git = (...args) => execFileSync('git', ['-c', 'user.name=t', '-c', 'user.email=t@example.com', ...args], { cwd: root, stdio: 'pipe', encoding: 'utf8' });
    const commit = (file, message) => {
      mkdirSync(dirname(join(root, file)), { recursive: true });
      writeFileSync(join(root, file), message);
      git('add', '.');
      git('commit', '-qm', message);
    };
    git('init', '-q', '-b', 'main');
    commit('README.md', 'base');
    git('checkout', '-qb', 'feature');
    commit('tests/desktop.test.mjs', 'feature');
    git('checkout', '-q', 'main');
    // Lands on main after the branch point; must not count as part of the PR.
    commit('apps/desktop/src/main.rs', 'other merge');
    git('merge', '-q', '--no-ff', '-m', 'merge', 'feature');
    assert.deepEqual(run(root, { GITHUB_EVENT_NAME: 'pull_request' }), { ...none, node: true });
    // Without a known previous commit, every job runs.
    assert.deepEqual(run(root, { GITHUB_EVENT_NAME: 'push', CI_BEFORE: '0'.repeat(40) }), all);
    assert.deepEqual(run(root, { GITHUB_EVENT_NAME: 'workflow_dispatch' }), all);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});
