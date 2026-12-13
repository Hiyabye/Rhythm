import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, statSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { stageAppImageTools } from '../scripts/stage-appimage-tools.mjs';

const tool = Buffer.from('pinned appimagetool bytes');
const runtime = Buffer.from('pinned runtime bytes');
const pin = (url, bytes) => ({ url, bytes: bytes.length, sha256: createHash('sha256').update(bytes).digest('hex') });
const pins = {
  appimagetool: pin('https://example.invalid/1.0/appimagetool-x86_64.AppImage', tool),
  runtime: pin('https://example.invalid/2.0/runtime-x86_64', runtime),
};
const bodies = new Map([[pins.appimagetool.url, tool], [pins.runtime.url, runtime]]);

function stage(t, { replies = bodies } = {}) {
  const cwd = mkdtempSync(join(tmpdir(), 'rhythm-stage-appimage-'));
  t.after(() => rmSync(cwd, { recursive: true, force: true }));
  const fetched = [];
  const run = () => stageAppImageTools({
    cwd, pins, log: () => {}, wait: async () => {},
    fetchImpl: async (url) => {
      fetched.push(url);
      return { ok: true, status: 200, body: [replies.get(url)] };
    },
  });
  return { cwd, fetched, run, cache: join(cwd, 'target', 'appimage-cache'), output: join(cwd, 'target', 'appimage-tools') };
}

test('stages both pinned tools as executables and reuses the verified cache', { skip: process.platform === 'win32' && 'POSIX modes' }, async (t) => {
  const tools = stage(t);
  assert.equal(await tools.run(), tools.output);
  assert.deepEqual(tools.fetched, [pins.appimagetool.url, pins.runtime.url]);
  assert.deepEqual(readdirSync(tools.output).sort(), ['appimagetool', 'runtime']);
  assert.ok(readFileSync(join(tools.output, 'appimagetool')).equals(tool));
  assert.ok(readFileSync(join(tools.output, 'runtime')).equals(runtime));
  for (const name of ['appimagetool', 'runtime']) assert.equal(statSync(join(tools.output, name)).mode & 0o777, 0o755, name);
  assert.deepEqual(readdirSync(tools.cache).sort(), ['appimagetool-x86_64.AppImage', 'runtime-x86_64']);

  // A stale extra file goes, and the cached downloads are not fetched again.
  writeFileSync(join(tools.output, 'stale'), 'old');
  await tools.run();
  assert.deepEqual(readdirSync(tools.output).sort(), ['appimagetool', 'runtime']);
  assert.equal(tools.fetched.length, 2);
});

test('a cached tool that no longer matches its pin is downloaded again', async (t) => {
  const tools = stage(t);
  mkdirSync(tools.cache, { recursive: true });
  // The same size as the pin: only the SHA-256 tells it apart.
  const tampered = Buffer.from('pinned runtime BYTES');
  assert.equal(tampered.length, runtime.length);
  writeFileSync(join(tools.cache, 'runtime-x86_64'), tampered);
  writeFileSync(join(tools.cache, 'appimagetool-x86_64.AppImage'), tool);
  await tools.run();
  assert.deepEqual(tools.fetched, [pins.runtime.url]);
  assert.ok(readFileSync(join(tools.output, 'runtime')).equals(runtime));
});

test('a download that does not match its pin stages nothing', async (t) => {
  const tools = stage(t, { replies: new Map([[pins.appimagetool.url, Buffer.from('other bytes of a tool')]]) });
  await assert.rejects(tools.run, /does not match its pinned size and SHA-256/);
  assert.equal(existsSync(join(tools.cache, 'appimagetool-x86_64.AppImage')), false);
  assert.deepEqual(readdirSync(tools.output), []);
});
