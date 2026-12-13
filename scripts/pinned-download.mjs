// Pinned downloads shared by the staging scripts (llama.cpp, NSIS, the
// AppImage tools): a file is used only when it matches the size and SHA-256
// recorded for it, whether it comes from the cache or the network.
import { createHash } from 'node:crypto';
import { closeSync, existsSync, openSync, readFileSync, renameSync, rmSync, writeSync } from 'node:fs';
import { join } from 'node:path';

// GitHub's release CDN intermittently answers CI runners with 5xx or 429; retry
// those and network errors with backoff, but fail at once on any other status.
const DOWNLOAD_ATTEMPTS = 5;
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

async function fetchWithRetry(url, fetchImpl, wait, log) {
  for (let attempt = 1; ; attempt += 1) {
    let failure;
    try {
      const response = await fetchImpl(url);
      if (response.ok) return response;
      failure = new Error(`Download failed (${response.status}): ${url}`);
      if (response.status !== 429 && response.status < 500) throw failure;
    } catch (error) {
      if (error === failure) throw error;
      failure = error;
    }
    if (attempt === DOWNLOAD_ATTEMPTS) throw failure;
    const delay = 5000 * 2 ** (attempt - 1);
    log(`${failure.message}; retrying in ${delay / 1000} s (${attempt}/${DOWNLOAD_ATTEMPTS - 1}).`);
    await wait(delay);
  }
}

// Streams `url` into `destination` through a `.part` file, published only when
// it matches the pinned size and SHA-256.
async function downloadPinned(url, destination, { bytes, sha256 }, fetchImpl, wait, log) {
  const response = await fetchWithRetry(url, fetchImpl, wait, log);
  const partial = `${destination}.part`;
  const hash = createHash('sha256');
  let received = 0;
  const file = openSync(partial, 'w');
  let complete = false;
  try {
    for await (const chunk of response.body) {
      received += chunk.length;
      if (received > bytes) throw new Error(`Download is larger than the pinned ${bytes} bytes: ${url}`);
      hash.update(chunk);
      writeSync(file, chunk);
    }
    if (received !== bytes || hash.digest('hex') !== sha256) {
      throw new Error(`Downloaded archive does not match its pinned size and SHA-256: ${url}`);
    }
    complete = true;
  } finally {
    closeSync(file);
    if (complete) renameSync(partial, destination);
    else rmSync(partial, { force: true });
  }
}

function matchesPin(file, { bytes, sha256 }) {
  const content = readFileSync(file);
  return content.length === bytes && createHash('sha256').update(content).digest('hex') === sha256;
}

/**
 * Makes `file` hold the pinned bytes of `url`: a cached copy is kept only if
 * it still matches `pin` ({ bytes, sha256 }), otherwise it is downloaded again.
 */
export async function ensurePinned(url, file, pin, { fetchImpl = fetch, wait = sleep, log = console.log, what = url } = {}) {
  if (existsSync(file) && !matchesPin(file, pin)) rmSync(file);
  if (existsSync(file)) return;
  log(`Downloading ${what}.`);
  await downloadPinned(url, file, pin, fetchImpl, wait, log);
}

// The system tar reads both tar and zip archives: bsdtar on macOS and the one
// in System32 on Windows, where PATH may put Git's GNU tar first, which cannot
// read zip files.
export function systemTar(platform, env) {
  return platform === 'win32' ? join(env.SystemRoot ?? 'C:\\Windows', 'System32', 'tar.exe') : 'tar';
}
