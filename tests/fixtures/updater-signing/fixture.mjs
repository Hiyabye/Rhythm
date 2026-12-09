import { readFileSync } from 'node:fs';
import assert from 'node:assert/strict';

export const readFixture = (name) => readFileSync(new URL(name, import.meta.url), 'utf8');
export const signingEnv = {
  RHYTHM_UPDATER_PRIVATE_KEY: readFixture('disposable.key').trim(),
  RHYTHM_UPDATER_PRIVATE_KEY_PASSWORD: readFixture('password.txt').trim(),
  RHYTHM_UPDATER_PUBKEY: readFixture('disposable.key.pub').trim(),
};

export const signatureTimestamp = (signature) =>
  Number(Buffer.from(signature, 'base64').toString('utf8').match(/^trusted comment: timestamp:(\d+)\t/m)?.[1]);

// Mask only the two 64-byte signatures, retaining all framing and metadata.
export function signatureLayout(signature) {
  const text = Buffer.from(signature, 'base64').toString('utf8');
  assert.equal(Buffer.from(text).toString('base64'), signature);
  const lines = text.split('\n');
  assert.equal(lines.length, 5);
  assert.equal(lines[4], '');
  const artifact = Buffer.from(lines[1], 'base64');
  const global = Buffer.from(lines[3], 'base64');
  assert.equal(artifact.length, 74);
  assert.equal(global.length, 64);
  assert.equal(artifact.toString('base64'), lines[1]);
  assert.equal(global.toString('base64'), lines[3]);
  artifact.fill(0, 10);
  global.fill(0);
  lines[1] = artifact.toString('base64');
  lines[3] = global.toString('base64');
  return Buffer.from(lines.join('\n')).toString('base64');
}
