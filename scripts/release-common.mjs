import { createHash } from 'node:crypto';
import { copyFileSync, mkdtempSync, readFileSync, renameSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

// Appends --remap-path-prefix flags to the build's Rust flags. `remaps` is a
// list of [from, to] pairs; the last matching remap wins.
export function remapFlags(env, remaps) {
  // Cargo prefers CARGO_ENCODED_RUSTFLAGS over RUSTFLAGS; keep either.
  const existing = env.CARGO_ENCODED_RUSTFLAGS
    ?? (env.RUSTFLAGS ?? '').split(/\s+/).filter(Boolean).join('\x1f');
  const flags = [existing, ...remaps.map(([from, to]) => `--remap-path-prefix=${from}=${to}`)]
    .filter(Boolean).join('\x1f');
  return { ...env, CARGO_ENCODED_RUSTFLAGS: flags };
}

export const sha256Hex = (bytes) => createHash('sha256').update(bytes).digest('hex');

// The `shasum -a 256` line for a distribution file.
export function checksumLine(name, bytes) {
  const digest = sha256Hex(bytes);
  return { digest, text: `${digest}  ${name}\n` };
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
    const { digest, text } = checksumLine(name, readFileSync(published));
    writeFileSync(join(pending, name + '.sha256'), text);
    const files = [name, name + '.sha256 (' + digest + ')', ...addUpdaterFiles(pending, published)];
    renameSync(pending, distribution);
    console.log('Distribution files in ' + distribution + ':\n  ' + files.join('\n  '));
  } finally {
    rmSync(pending, { recursive: true, force: true });
  }
}
