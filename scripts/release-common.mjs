import { createHash } from 'node:crypto';
import { copyFileSync, mkdtempSync, readFileSync, renameSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

// Appends `flags` to the build's Rust flags.
export function addRustFlags(env, flags) {
  // Cargo prefers CARGO_ENCODED_RUSTFLAGS over RUSTFLAGS; keep either.
  const existing = env.CARGO_ENCODED_RUSTFLAGS
    ?? (env.RUSTFLAGS ?? '').split(/\s+/).filter(Boolean).join('\x1f');
  return { ...env, CARGO_ENCODED_RUSTFLAGS: [existing, ...flags].filter(Boolean).join('\x1f') };
}

// Appends the --remap-path-prefix flags that keep the builder's paths out of a
// release binary: the home directory, CARGO_HOME and the checkout become
// folders under `root`. The last matching remap wins, so the most specific
// comes last.
export function builderRemaps(env, { home, checkout, root }) {
  const remaps = [[home, 'home'], [env.CARGO_HOME ?? join(home, '.cargo'), 'cargo'], [checkout, 'rhythm']];
  return addRustFlags(env, remaps.map(([from, to]) => `--remap-path-prefix=${from}=${root}${to}`));
}

/**
 * Publishes `file` as `name` with its checksum, plus the updater files that
 * `addUpdaterFiles(pending, published)` writes into the staging directory and
 * names. All files appear together: they are staged in a temporary sibling
 * that is renamed to `distribution`, and nothing is left behind on failure.
 */
export function publishDistribution(distribution, file, name, addUpdaterFiles = () => []) {
  const pending = mkdtempSync(distribution + '-');
  try {
    const published = join(pending, name);
    copyFileSync(file, published);
    const digest = createHash('sha256').update(readFileSync(published)).digest('hex');
    // The `shasum -a 256` format.
    writeFileSync(join(pending, name + '.sha256'), `${digest}  ${name}\n`);
    const files = [name, name + '.sha256 (' + digest + ')', ...addUpdaterFiles(pending, published)];
    renameSync(pending, distribution);
    console.log('Distribution files in ' + distribution + ':\n  ' + files.join('\n  '));
  } finally {
    rmSync(pending, { recursive: true, force: true });
  }
}
