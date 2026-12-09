import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';
import { verifyArtifact } from '../scripts/verify-update.mjs';
import { readFixture, signatureLayout, signatureTimestamp, signingEnv } from './fixtures/updater-signing/fixture.mjs';

test('the Node signer matches the committed Tauri signature layout and both signatures verify', async () => {
  const { signArtifact } = await import('../scripts/sign-update.mjs');
  const fileName = 'payload.txt';
  const bytes = Buffer.from(readFixture(fileName));
  const tauriSignature = readFixture(fileName + '.sig');
  const version = '9.9.9';
  const timestamp = signatureTimestamp(tauriSignature);
  const signature = signArtifact({
    bytes, fileName, version, timestamp,
    privateKey: signingEnv.RHYTHM_UPDATER_PRIVATE_KEY, password: signingEnv.RHYTHM_UPDATER_PRIVATE_KEY_PASSWORD,
  });
  assert.equal(signatureLayout(signature), signatureLayout(tauriSignature));
  const verify = (signature) => verifyArtifact({
    bytes, fileName, version, signature, publicKey: signingEnv.RHYTHM_UPDATER_PUBKEY,
  });
  const fields = { timestamp: String(timestamp), file: fileName, version };
  assert.deepEqual(verify(signature), fields);
  assert.deepEqual(verify(tauriSignature), fields);
});

test('the CLI hides accidentally pasted credentials in file and version arguments', async (t) => {
  const cwd = mkdtempSync(join(tmpdir(), 'rhythm-signer-cli-'));
  t.after(() => rmSync(cwd, { recursive: true, force: true }));
  const cli = fileURLToPath(new URL('../scripts/sign-update.mjs', import.meta.url));
  const marker = 'disposable-secret-marker';
  writeFileSync(join(cwd, 'payload.txt'), 'test artifact');
  await t.test('missing path', () => {
    const result = spawnSync(process.execPath, [cli, '--file', marker, '--version', '9.9.9'],
      { cwd, env: { ...process.env, ...signingEnv }, encoding: 'utf8' });
    assert.equal(result.status, 1);
    assert.ok(!result.stderr.includes(marker), 'the supplied path appeared in stderr');
    assert.match(result.stderr, /Could not read updater package/);
    assert.deepEqual(readdirSync(cwd), ['payload.txt']);
  });
  await t.test('invalid version', () => {
    const result = spawnSync(process.execPath, [cli, '--file', 'payload.txt', '--version', marker],
      { cwd, env: { ...process.env, ...signingEnv }, encoding: 'utf8' });
    assert.deepEqual(readdirSync(cwd), ['payload.txt'], 'the invalid version reached a written signature');
    assert.equal(result.status, 1);
    assert.ok(!result.stderr.includes(marker), 'the supplied version appeared in stderr');
    assert.match(result.stderr, /Invalid updater version/);
  });
  await t.test('unwritable signature path', () => {
    writeFileSync(join(cwd, marker), 'test artifact');
    mkdirSync(join(cwd, marker + '.sig'));
    const result = spawnSync(process.execPath, [cli, '--file', marker, '--version', '9.9.9'],
      { cwd, env: { ...process.env, ...signingEnv }, encoding: 'utf8' });
    assert.equal(result.status, 1);
    assert.ok(!result.stderr.includes(marker), 'the signature path appeared in stderr');
    assert.match(result.stderr, /Could not write updater signature/);
    assert.deepEqual(readdirSync(join(cwd, marker + '.sig')), []);
  });
});

test('decrypted seed and public half must agree independently of the checksum field', async () => {
  const { signArtifact } = await import('../scripts/sign-update.mjs');
  const [comment, encoded] = Buffer.from(signingEnv.RHYTHM_UPDATER_PRIVATE_KEY, 'base64').toString('utf8').split('\n');
  const key = Buffer.from(encoded, 'base64');
  function signWithFlippedByte(offset) {
    const changed = Buffer.from(key);
    changed[offset] ^= 1;
    const privateKey = Buffer.from(comment + '\n' + changed.toString('base64') + '\n').toString('base64');
    return signArtifact({
      bytes: Buffer.from('test artifact'), fileName: 'payload.txt', version: '9.9.9',
      privateKey, password: signingEnv.RHYTHM_UPDATER_PRIVATE_KEY_PASSWORD,
    });
  }
  assert.throws(() => signWithFlippedByte(54 + 40), /Check the password and key/);
  const signature = signWithFlippedByte(54 + 72);
  assert.equal(verifyArtifact({
    bytes: Buffer.from('test artifact'), fileName: 'payload.txt', version: '9.9.9',
    signature, publicKey: signingEnv.RHYTHM_UPDATER_PUBKEY,
  }).version, '9.9.9');
});

test('the byte signer validates semver and accepts prerelease and build identifiers', async () => {
  const { signArtifact } = await import('../scripts/sign-update.mjs');
  const args = {
    bytes: Buffer.from('test artifact'), fileName: 'payload.txt',
    privateKey: signingEnv.RHYTHM_UPDATER_PRIVATE_KEY, password: signingEnv.RHYTHM_UPDATER_PRIVATE_KEY_PASSWORD,
  };
  for (const version of ['disposable-secret-marker', '01.0.0', '1.0.0-01', '1.0.0\n']) {
    assert.throws(() => signArtifact({ ...args, version }), /Invalid updater version/);
  }
  const version = '1.2.3-rc.1+build.001';
  const signature = signArtifact({ ...args, version });
  assert.equal(verifyArtifact({ ...args, version, signature, publicKey: signingEnv.RHYTHM_UPDATER_PUBKEY }).version, version);
});

test('scrypt picks the CPU-limited and memory-limited parameters', async () => {
  const { scryptOptions } = await import('../scripts/sign-update.mjs');
  // 32768 < 8 MiB / 32, so N = 32768 / (4 * 8) and p = 1.
  assert.deepEqual(scryptOptions(32768n, 8388608n), { N: 1024, r: 8, p: 1, maxmem: 1051648 });
  // 1048576 >= 8 MiB / 32, so N = 8 MiB / (128 * 8) and p = 1048576 / (4 * N * 8).
  assert.deepEqual(scryptOptions(1048576n, 8388608n), { N: 8192, r: 8, p: 4, maxmem: 8394752 });
  assert.throws(() => scryptOptions(1048576n, 1073741825n), /Unsupported updater private key scrypt limits/);
  assert.throws(() => scryptOptions(33554433n, 33554432n), /Unsupported updater private key scrypt limits/);
});
