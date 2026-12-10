import { existsSync, mkdirSync, readFileSync, rmSync } from 'node:fs';
import { join } from 'node:path';
import { sha256Hex } from './release-common.mjs';
import { downloadPinned } from './stage-llama.mjs';

export const nsisPin = {
  version: '3.13',
  url: 'https://github.com/tauri-apps/binary-releases/releases/download/nsis-3.13/nsis-3.13.zip',
  bytes: 2363925,
  sha256: 'ba63dffc4410ee89193e1cb5a41989991bd77c61068da17e3156d136b7b0b3d8',
};

export async function stageNsis({ cwd, extractDir, env, run, pin = nsisPin, fetchImpl = fetch, wait, log }) {
  const name = 'nsis-' + pin.version;
  const cache = join(cwd, 'target', 'nsis-cache');
  const archive = join(cache, name + '.zip');
  mkdirSync(cache, { recursive: true });
  if (existsSync(archive)) {
    const cached = readFileSync(archive);
    if (cached.length !== pin.bytes || sha256Hex(cached) !== pin.sha256) rmSync(archive);
  }
  if (!existsSync(archive)) await downloadPinned(pin.url, archive, pin, fetchImpl, wait, log);
  // Git's tar earlier on PATH may be unable to extract ZIP files.
  const tar = join(env.SystemRoot ?? 'C:\\Windows', 'System32', 'tar.exe');
  run(tar, ['-xf', archive, '-C', extractDir]);
  const makensis = join(extractDir, name, 'Bin', 'makensis.exe');
  if (!existsSync(makensis)) throw new Error('Pinned NSIS archive did not contain ' + makensis);
  return makensis;
}
