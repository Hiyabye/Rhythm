import { execFileSync } from 'node:child_process';
import { appendFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

// Decides which CI jobs a change needs. A path missing from a rule silently
// skips its checks, so rules err toward running, and any workflow or action
// change runs everything. Issue and pull request templates run nothing.
const workflow = /^\.github\/(workflows|actions)\//;
const rules = {
  frontend: [/^src\//, /^tests\//, /^scripts\//, /^package(-lock)?\.json$/, /^index\.html$/,
    /^vite\.config\.ts$/, /^tsconfig\.json$/, /^playwright(\.screenshots)?\.config\.ts$/,
    // tests/capabilities.test.mjs compares these Rust-side files with src/.
    /^src-tauri\/(build\.rs|src\/main\.rs|capabilities\/)/,
    // tests/desktop.test.mjs compares bundled notices against the Tauri config.
    /^src-tauri\/tauri\.conf\.json$/,
    // tests/desktop-windows.test.mjs checks that every license notice is bundled.
    /^assets\/licenses\//,
    // tests/desktop.test.mjs copies the app's license into its bundle fixture.
    /^LICENSE$/,
    // tests/ui/interest-picker.spec.ts reads the sensitive-topic markers.
    /^crates\/core\/src\/storage\/personalization\/topics\.rs$/],
  rust: [/^src-tauri\//, /^crates\//, /^apps\//, /^vendor\//, /^Cargo\.(toml|lock)$/, /^\.cargo\//, /^rust-toolchain/,
    /^(rustfmt|clippy)\.toml$/,
    // Windows CI runs these PowerShell scripts before its Rust tests.
    /^scripts\/[^/]+\.ps1$/,
    // Rust CI stages the pinned llama.cpp build; the real-server test runs it.
    /^scripts\/(stage-llama\.mjs|llama-cpp\.json)$/,
    // Rust tests read these through include_str!.
    /^src\/lib\/UpdaterSettings\.svelte$/, /^\.impeccable\/design\.json$/,
    /^tests\/fixtures\/updater-signing\//,
    // tauri-build fails when a bundled resource is missing or renamed.
    /^assets\/licenses\//],
  // Release builds run on main only; a pull request never builds packages.
  packaging: [/^scripts\//, /^src-tauri\/(tauri[^/]*\.conf\.json|build\.rs|Cargo\.toml)$/,
    /^crates\/[^/]+\/Cargo\.toml$/,
    /^apps\/desktop\/(Cargo\.toml|build\.rs|[^/]+\.rc)$/,
    /^src-tauri\/(icons|capabilities)\//, /^Cargo\.(toml|lock)$/,
    /^package(-lock)?\.json$/,
    // Bundled as app resources.
    /^LICENSE$/, /^assets\/licenses\//],
  // The feed Worker is its own npm package.
  worker: [/^worker\//],
  // The collector workflow's OCR step (#318); Python, tested on its own.
  meal_ocr: [/^crates\/collector\/meal-ocr\//],
};

// Markdown under src-tauri/, crates/ or scripts/ is documentation; no Rust
// build or test reads it.
const markdown = /\.md$/i;
const ignoresMarkdown = new Set(['rust', 'packaging']);

// `files` is null when the changed set is unknown, which runs everything.
export function classify(files, { pullRequest = false } = {}) {
  const all = files === null || files.some((file) => workflow.test(file));
  const flags = Object.fromEntries(Object.entries(rules).map(([name, patterns]) =>
    [name, all || files.some((file) => !(ignoresMarkdown.has(name) && markdown.test(file))
      && patterns.some((pattern) => pattern.test(file)))]));
  if (pullRequest) flags.packaging = false;
  return flags;
}

// Changed files for this event, or null when they cannot be determined. A
// rename is listed as its old and its new path, so a file moved out of an
// area still runs that area's checks.
function changedFiles({ event, before }) {
  const git = (...args) => execFileSync('git', args, { encoding: 'utf8' });
  // A pull request checks out its merge commit; the first parent is the base tip.
  if (event === 'pull_request') return git('diff', '--name-only', '--no-renames', 'HEAD^1', 'HEAD').split('\n').filter(Boolean);
  if (event !== 'push' || !before || /^0+$/.test(before)) return null;
  try {
    git('fetch', '--quiet', '--depth=1', 'origin', before);
  } catch {
    return null; // force-pushed or otherwise unreachable
  }
  return git('diff', '--name-only', '--no-renames', before, 'HEAD').split('\n').filter(Boolean);
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const event = process.env.GITHUB_EVENT_NAME;
  const files = changedFiles({ event, before: process.env.CI_BEFORE });
  console.log(files === null ? 'Changed files unknown; running every job.' : `Changed files:\n${files.join('\n')}`);
  const flags = classify(files, { pullRequest: event === 'pull_request' });
  console.log(flags);
  appendFileSync(process.env.GITHUB_OUTPUT, Object.entries(flags).map(([name, value]) => `${name}=${value}\n`).join(''));
}
