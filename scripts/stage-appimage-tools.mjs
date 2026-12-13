// Stages the pinned AppImage tools for the Linux package (#647) into
// target/appimage-tools/: appimagetool, which builds the image, and the
// static type2 runtime it prepends (MIT; it carries its statically linked
// libraries, see assets/licenses/AppImage-runtime-NOTICE.txt). Both are
// downloaded once into target/appimage-cache/ and must match the size and
// SHA-256 recorded in scripts/appimage-tools.json before anything is used.
import { chmodSync, copyFileSync, mkdirSync, readFileSync, rmSync } from 'node:fs';
import { basename, join, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import { ensurePinned } from './pinned-download.mjs';

const pinned = JSON.parse(readFileSync(new URL('./appimage-tools.json', import.meta.url), 'utf8'));

export async function stageAppImageTools({ cwd = process.cwd(), pins = pinned, fetchImpl, wait, log = console.log } = {}) {
  const cache = resolve(cwd, 'target', 'appimage-cache');
  const output = resolve(cwd, 'target', 'appimage-tools');
  mkdirSync(cache, { recursive: true });
  rmSync(output, { recursive: true, force: true });
  mkdirSync(output);
  for (const [tool, pin] of Object.entries(pins)) {
    const cached = join(cache, basename(new URL(pin.url).pathname));
    await ensurePinned(pin.url, cached, pin, { fetchImpl, wait, log, what: `${tool} (${pin.url})` });
    const staged = join(output, tool);
    copyFileSync(cached, staged);
    chmodSync(staged, 0o755);
  }
  log(`Staged the pinned AppImage tools in ${output}.`);
  return output;
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? '').href) await stageAppImageTools();
