import { existsSync, mkdirSync, readFileSync, renameSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { sha256Hex } from './release-common.mjs';

export const nsisPin = {
  version: '3.13',
  url: 'https://github.com/tauri-apps/binary-releases/releases/download/nsis-3.13/nsis-3.13.zip',
  bytes: 2363925,
  sha256: 'ba63dffc4410ee89193e1cb5a41989991bd77c61068da17e3156d136b7b0b3d8',
};

export async function stageNsis({ cwd, extractDir, env, run, pin = nsisPin, fetchImpl = fetch }) {
  const name = 'nsis-' + pin.version;
  const cache = join(cwd, 'target', 'nsis-cache');
  const archive = join(cache, name + '.zip');
  const matchesPin = (bytes) => bytes.length === pin.bytes && sha256Hex(bytes) === pin.sha256;
  mkdirSync(cache, { recursive: true });
  if (!existsSync(archive) || !matchesPin(readFileSync(archive))) {
    const response = await fetchImpl(pin.url);
    if (!response.ok) throw new Error('NSIS download failed (' + response.status + ').');
    const chunks = [];
    let received = 0;
    for await (const chunk of response.body) {
      received += chunk.length;
      if (received > pin.bytes) throw new Error('NSIS archive exceeds its pinned size.');
      chunks.push(chunk);
    }
    const bytes = Buffer.concat(chunks, received);
    if (!matchesPin(bytes)) throw new Error('NSIS archive does not match its pinned size and SHA-256.');

    // Only a validated archive is published to the shared cache.
    const partial = join(extractDir, name + '.zip.part');
    try {
      writeFileSync(partial, bytes);
      renameSync(partial, archive);
    } finally {
      rmSync(partial, { force: true });
    }
  }
  // Git's tar earlier on PATH may be unable to extract ZIP files.
  const tar = join(env.SystemRoot ?? 'C:\\Windows', 'System32', 'tar.exe');
  run(tar, ['-xf', archive, '-C', extractDir]);
  const makensis = join(extractDir, name, 'Bin', 'makensis.exe');
  if (!existsSync(makensis)) throw new Error('Pinned NSIS archive did not contain ' + makensis);
  return makensis;
}
